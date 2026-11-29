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

impl CropScanApp {
    /// Selections in the order their PDF appears in the PDF FILES list, then in
    /// page order within that PDF. Ties keep their creation order.
    pub(super) fn ordered_crops(&self) -> Vec<&Crop> {
        let mut crops = self.crops.iter().collect::<Vec<_>>();
        crops.sort_by_key(|crop| {
            let document = self
                .documents
                .iter()
                .position(|document| document.id == crop.document_id)
                .unwrap_or(usize::MAX);
            (document, crop.page)
        });
        crops
    }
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

/// Places the full PDF page behind the selection viewer. The page keeps the
/// PDF's aspect ratio, is scaled so the transformed selection fills the largest
/// box inside `viewer`, and is translated until the selection's centre sits at
/// the centre of that box.
pub(super) fn selection_page_bounds(
    viewer: Bounds<Pixels>,
    page_aspect: f32,
    rect: NormRect,
    quarter_turns: u8,
    selection_aspect: f32,
) -> Option<Bounds<Pixels>> {
    if !page_aspect.is_finite()
        || page_aspect <= 0.0
        || !selection_aspect.is_finite()
        || selection_aspect <= 0.0
        || rect.w <= 0.0
        || rect.h <= 0.0
    {
        return None;
    }

    let turns = quarter_turns % 4;
    // The selection's height in page-height units once quarter turns are
    // applied. Odd turns swap the selection's width and height on screen.
    let displayed_height = if turns.is_multiple_of(2) {
        rect.h
    } else {
        rect.w * page_aspect
    };
    if displayed_height <= 0.0 {
        return None;
    }

    let target = contained_bounds(viewer, selection_aspect);
    let page_height = target.size.height.as_f32() / displayed_height;
    let page_width = page_height * page_aspect;
    if !page_width.is_finite() || !page_height.is_finite() {
        return None;
    }

    let center_x = rect.x + rect.w / 2.0;
    let center_y = rect.y + rect.h / 2.0;
    let origin = Point::new(
        target.center().x - px(center_x * page_width),
        target.center().y - px(center_y * page_height),
    );
    Some(Bounds::new(
        origin,
        gpui::size(px(page_width), px(page_height)),
    ))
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
    let (base_width, base_height) = if turns.is_multiple_of(2) {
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
