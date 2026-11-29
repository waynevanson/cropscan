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

/// Draws the tilted rectangle produced by the selection's tilt transform. The
/// rectangle is scaled to fit inside the selection's axis-aligned page bounds,
/// matching `apply_tilt`.
pub(super) fn paint_tilt_rect(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    quarter_turns: u8,
    degrees: f32,
    color: Hsla,
) {
    if degrees.abs() < 0.01 {
        return;
    }
    let width = bounds.size.width.as_f32();
    let height = bounds.size.height.as_f32();
    if width <= 0.0 || height <= 0.0 {
        return;
    }

    // Tilt is applied after quarter turns, so the overlay angle and the base
    // rectangle both need to follow the selection's rotation. The viewer shows
    // the tilt with the opposite sign from the page-space overlay.
    let turns = quarter_turns % 4;
    let theta = turns as f32 * std::f32::consts::FRAC_PI_2 - degrees.to_radians();
    let (base_width, base_height) = if turns % 2 == 0 {
        (width, height)
    } else {
        (height, width)
    };
    let cos = theta.cos().abs();
    let sin = theta.sin().abs();
    let max_scale_x = width / (base_width * cos + base_height * sin);
    let max_scale_y = height / (base_width * sin + base_height * cos);
    let scale = max_scale_x.min(max_scale_y).min(1.0) * 0.999;
    let half_width = base_width * scale / 2.0;
    let half_height = base_height * scale / 2.0;
    let center = bounds.center();
    let cos = theta.cos();
    let sin = theta.sin();
    let rotate = |x: f32, y: f32| {
        Point::new(
            px(center.x.as_f32() + x * cos - y * sin),
            px(center.y.as_f32() + x * sin + y * cos),
        )
    };
    let corners = [
        rotate(-half_width, -half_height),
        rotate(half_width, -half_height),
        rotate(half_width, half_height),
        rotate(-half_width, half_height),
    ];

    let mut fill = PathBuilder::fill();
    fill.move_to(corners[0]);
    for corner in &corners[1..] {
        fill.line_to(*corner);
    }
    fill.close();
    if let Ok(path) = fill.build() {
        window.paint_path(path, color.opacity(0.08));
    }

    let mut stroke = PathBuilder::stroke(px(1.0));
    stroke.move_to(corners[0]);
    for corner in &corners[1..] {
        stroke.line_to(*corner);
    }
    stroke.close();
    if let Ok(path) = stroke.build() {
        window.paint_path(path, color.opacity(0.85));
    }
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
