use std::sync::Arc;

use anyhow::{Context, Result, bail};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::RgbaImage;

/// A rendered PDF page in unpremultiplied RGBA order.
#[derive(Clone)]
pub struct PageBitmap {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl PageBitmap {
    pub fn to_rgba_image(&self) -> Result<RgbaImage> {
        RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .context("PDF renderer returned an invalid RGBA buffer")
    }
}

/// Reads page dimensions without rasterising the pages.
pub fn inspect(bytes: &Arc<Vec<u8>>) -> Result<Vec<(f32, f32)>> {
    let pdf =
        Pdf::new(bytes.clone()).map_err(|err| anyhow::anyhow!("not a readable PDF ({err:?})"))?;
    let sizes = pdf
        .pages()
        .iter()
        .map(|page| page.render_dimensions())
        .collect::<Vec<_>>();

    if sizes.is_empty() {
        bail!("the PDF contains no pages");
    }

    Ok(sizes)
}

/// Rasterises one page with a white background at `scale` times PDF points.
pub fn render_page(bytes: &Arc<Vec<u8>>, page_index: usize, scale: f32) -> Result<PageBitmap> {
    let pdf =
        Pdf::new(bytes.clone()).map_err(|err| anyhow::anyhow!("not a readable PDF ({err:?})"))?;
    let pages = pdf.pages();
    let page = pages
        .get(page_index)
        .with_context(|| format!("page {} does not exist", page_index + 1))?;

    let cache = RenderCache::new();
    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let pixmap = render(
        page,
        &cache,
        &interpreter_settings,
        &render_settings,
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: WHITE,
        },
    );

    let width = u32::from(pixmap.width());
    let height = u32::from(pixmap.height());
    let rgba = pixmap.take_rgba8(ImageAlphaType::Alpha);

    if rgba.len() != width as usize * height as usize * 4 {
        bail!("PDF renderer returned an unexpected buffer length");
    }

    Ok(PageBitmap {
        width,
        height,
        rgba,
    })
}
