use std::sync::Arc;

use anyhow::{Context, Result, bail};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::page::Page;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{PixmapSettings, RenderCache, RenderSettings, render, render_into};
use image::RgbaImage;

use crate::model::{NormRect, PixelRegion, rotated_pixel_region};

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

/// Returns the pixel dimensions a page is rendered at for `scale`. This matches
/// the dimensions used by [`render_page`].
pub fn pixel_size(page_size: (f32, f32), scale: f32) -> (u32, u32) {
    (
        u32::from((page_size.0 * scale) as u16),
        u32::from((page_size.1 * scale) as u16),
    )
}

/// Rasterises only the requested pixel region of a page at `scale` times PDF
/// points. The result is the same pixel grid a full-page render followed by a
/// crop would produce, but memory and rasterisation work are proportional to
/// the region instead of the page.
pub fn render_page_selection(
    bytes: &Arc<Vec<u8>>,
    page_index: usize,
    scale: f32,
    rect: NormRect,
    rotation_degrees: f32,
) -> Result<(PageBitmap, u32, u32)> {
    let pdf =
        Pdf::new(bytes.clone()).map_err(|err| anyhow::anyhow!("not a readable PDF ({err:?})"))?;
    let pages = pdf.pages();
    let page = pages
        .get(page_index)
        .with_context(|| format!("page {} does not exist", page_index + 1))?;

    let (page_width, page_height) = pixel_size(page.render_dimensions(), scale);
    let selection = rect.pixel_rect(page_width, page_height);
    let region = rotated_pixel_region(selection, rotation_degrees);
    let bitmap = render_page_region_inner(page, scale, region)?;
    Ok((bitmap, selection.width, selection.height))
}

fn render_page_region_inner(
    page: &Page<'_>,
    scale: f32,
    region: PixelRegion,
) -> Result<PageBitmap> {
    if region.width == 0 || region.height == 0 {
        bail!("the region does not cover any pixels");
    }
    let width = u16::try_from(region.width).context("the selection is too wide to render")?;
    let height = u16::try_from(region.height).context("the selection is too tall to render")?;

    let mut ctx = RenderContext::new(width, height);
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
