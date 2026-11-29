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

/// Draws a rotated selection rectangle. The selection is stored as an
/// unrotated rectangle plus an angle; both the fill and the outline follow the
/// rotation so there is no separate tilt box inside an axis-aligned box.
pub(super) fn paint_rotated_rect(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    degrees: f32,
    color: Hsla,
    fill_opacity: f32,
    stroke_opacity: f32,
) {
    let corners = rotated_bounds_corners(bounds, degrees);
    let mut fill_path = PathBuilder::fill();
    fill_path.move_to(corners[0]);
    for corner in &corners[1..] {
        fill_path.line_to(*corner);
    }
    fill_path.close();
    if let Ok(path) = fill_path.build() {
        window.paint_path(path, color.opacity(fill_opacity));
    }

    let mut stroke_path = PathBuilder::stroke(px(1.0));
    stroke_path.move_to(corners[0]);
    for corner in &corners[1..] {
        stroke_path.line_to(*corner);
    }
    stroke_path.close();
    if let Ok(path) = stroke_path.build() {
        window.paint_path(path, color.opacity(stroke_opacity));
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
    rotation_degrees: f32,
) -> Option<ThumbSource> {
    let (page_width, page_height) = image.dimensions();
    let selection = rect.pixel_rect(page_width, page_height);
    if selection.width == 0 || selection.height == 0 {
        return None;
    }

    // The stored rectangle is unrotated. Keep the rotated selection's bounding
    // box so the transform can undo the rotation without running out of pixels.
    let region = rotated_pixel_region(selection, rotation_degrees);
    let region_image = crop_region_with_white(image, region)?;
    let longest = region.width.max(region.height).max(1);
    let scale = (THUMBNAIL_SIDE as f32 / longest as f32).min(1.0);
    let width = ((region.width as f32 * scale).round() as u32).max(1);
    let height = ((region.height as f32 * scale).round() as u32).max(1);
    let resized = if width == region.width && height == region.height {
        region_image
    } else {
        image::imageops::resize(
            &region_image,
            width,
            height,
            image::imageops::FilterType::Triangle,
        )
    };
    if resized.width() == 0 || resized.height() == 0 {
        return None;
    }

    Some(ThumbSource {
        selection_width: ((selection.width as f32 * scale).round() as u32)
            .max(1)
            .min(resized.width()),
        selection_height: ((selection.height as f32 * scale).round() as u32)
            .max(1)
            .min(resized.height()),
        image: Arc::new(resized),
    })
}
