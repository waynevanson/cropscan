use std::sync::Arc;

use anyhow::{Context, Result, bail};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings, render, render_into};
use image::RgbaImage;

use crate::model::NormRect;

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

/// Rasterises only the part of a page covered by `rect` at `scale` times PDF
/// points. The result is the same pixel grid a full-page render followed by a
/// crop would produce, but memory and rasterisation work are proportional to
/// the crop instead of the page.
pub fn render_page_region(
    bytes: &Arc<Vec<u8>>,
    page_index: usize,
    scale: f32,
    rect: NormRect,
) -> Result<PageBitmap> {
    let pdf =
        Pdf::new(bytes.clone()).map_err(|err| anyhow::anyhow!("not a readable PDF ({err:?})"))?;
    let pages = pdf.pages();
    let page = pages
        .get(page_index)
        .with_context(|| format!("page {} does not exist", page_index + 1))?;

    // Match `render_page`'s dimensions so normalised crops map to exactly the
    // same pixels whether they are rendered on their own or taken from a page.
    let (page_width, page_height) = page.render_dimensions();
    let full_width = u32::from((page_width * scale) as u16);
    let full_height = u32::from((page_height * scale) as u16);
    let region = rect.pixel_rect(full_width, full_height);
    if region.width == 0 || region.height == 0 {
        bail!("the region does not cover any pixels");
    }

    let mut ctx = RenderContext::new(region.width as u16, region.height as u16);
    let transform = Affine::translate((-f64::from(region.x), -f64::from(region.y)))
        * Affine::scale_non_uniform(scale as f64, scale as f64)
        * page.initial_transform(true).to_kurbo();

    let cache = RenderCache::new();
    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    render_into(
        page,
        &cache,
        &interpreter_settings,
        &render_settings,
        &mut ctx,
        transform,
    );
    ctx.flush();

    let mut pixmap = Pixmap::new(ctx.width(), ctx.height());
    ctx.render_with(
        &mut pixmap,
        &mut Resources::default(),
        RasterizerSettings {
            target_init: TargetInit::Clear(WHITE),
            ..Default::default()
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
