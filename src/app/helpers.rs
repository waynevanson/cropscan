use super::*;

pub(super) fn default_output_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .map(|home| home.join("Pictures").join("CropScan"))
}

pub(super) fn buffer_color(index: usize) -> Hsla {
    rgb(BUFFER_COLORS[index % BUFFER_COLORS.len()]).into()
}

/// Pixels per PDF point for page previews. The base scale keeps a page readable
/// at 1x, and multiplying by the window scale factor stops HiDPI displays from
/// stretching the preview bitmap across twice as many device pixels.
pub(super) fn preview_scale_for(window: &Window) -> f32 {
    (BASE_PREVIEW_SCALE * window.scale_factor()).clamp(BASE_PREVIEW_SCALE, MAX_PREVIEW_SCALE)
}

pub(super) fn fit_bounds(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    const VIEWER_PADDING: f32 = 16.0;
    let available_width = (bounds.size.width.as_f32() - VIEWER_PADDING * 2.0).max(1.0);
    let available_height = (bounds.size.height.as_f32() - VIEWER_PADDING * 2.0).max(1.0);
    let available_aspect = available_width / available_height;

    let (width, height) = if available_aspect > aspect {
        (available_height * aspect, available_height)
    } else {
        (available_width, available_width / aspect)
    };

    Bounds::centered_at(bounds.center(), gpui::size(px(width), px(height)))
}

pub(super) fn contained_bounds(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let available_width = bounds.size.width.as_f32().max(1.0);
    let available_height = bounds.size.height.as_f32().max(1.0);
    let available_aspect = available_width / available_height;

    let (width, height) = if available_aspect > aspect {
        (available_height * aspect, available_height)
    } else {
        (available_width, available_width / aspect)
    };

    Bounds::centered_at(bounds.center(), gpui::size(px(width), px(height)))
}

pub(super) fn norm_to_bounds(image_bounds: Bounds<Pixels>, rect: NormRect) -> Bounds<Pixels> {
    Bounds::new(
        Point::new(
            image_bounds.origin.x + px(rect.x * image_bounds.size.width.as_f32()),
            image_bounds.origin.y + px(rect.y * image_bounds.size.height.as_f32()),
        ),
        gpui::size(
            px(rect.w * image_bounds.size.width.as_f32()),
            px(rect.h * image_bounds.size.height.as_f32()),
        ),
    )
}

pub(super) fn render_image(mut image: RgbaImage) -> Arc<RenderImage> {
    // GPUI expects BGRA in RenderImage; hayro and `image` give us RGBA.
    for pixel in image.as_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![image::Frame::new(image)]))
}

pub(super) fn thumbnail_source_from_image(
    image: &RgbaImage,
    rect: NormRect,
) -> Option<ThumbSource> {
    let (page_width, page_height) = image.dimensions();
    let selection = rect.pixel_rect(page_width, page_height);
    if selection.width == 0 || selection.height == 0 {
        return None;
    }

    let longest = selection.width.max(selection.height);
    let scale = (THUMBNAIL_SIDE as f32 / longest as f32).min(1.0);
    let width = ((selection.width as f32 * scale).round() as u32).max(1);
    let height = ((selection.height as f32 * scale).round() as u32).max(1);
    let region = image::imageops::crop_imm(
        image,
        selection.x,
        selection.y,
        selection.width,
        selection.height,
    )
    .to_image();
    let resized = if width == selection.width && height == selection.height {
        region
    } else {
        image::imageops::resize(
            &region,
            width,
            height,
            image::imageops::FilterType::Triangle,
        )
    };
    if resized.width() == 0 || resized.height() == 0 {
        return None;
    }

    Some(ThumbSource {
        selection_width: resized.width(),
        selection_height: resized.height(),
        image: Arc::new(resized),
    })
}
