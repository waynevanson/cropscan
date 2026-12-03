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

/// How much of the selection's own size stays visible around it when the
/// viewer zooms to a selection. `0.2` means 20% on each side.
pub(super) const SELECTION_VIEW_MARGIN: f32 = 0.2;

/// The page region currently visible in the PDF viewer. The whole page is
/// represented by `{ x: 0, y: 0, w: 1, h: 1 }`.
pub(super) fn clamp_page_view(mut view: NormRect) -> NormRect {
    view.w = view.w.clamp(0.01, 1.0);
    view.h = view.h.clamp(0.01, 1.0);
    view.x = view.x.clamp(0.0, 1.0 - view.w);
    view.y = view.y.clamp(0.0, 1.0 - view.h);
    view
}

/// Maps a normalised page region onto the canvas while keeping the page's
/// aspect ratio. A full-page view matches [`fit_bounds`].
pub(super) fn page_view_bounds(
    canvas: Bounds<Pixels>,
    page_aspect: f32,
    view: NormRect,
) -> Bounds<Pixels> {
    let view_aspect = (view.w * page_aspect) / view.h.max(0.0001);
    let target = fit_bounds(canvas, view_aspect);
    let scale = target.size.height.as_f32() / view.h.max(0.0001);
    let page_width = page_aspect * scale;
    let page_height = scale;
    let origin = Point::new(
        target.center().x - px((view.x + view.w / 2.0) * page_width),
        target.center().y - px((view.y + view.h / 2.0) * page_height),
    );
    Bounds::new(origin, gpui::size(px(page_width), px(page_height)))
}

/// The normalised bounds of a selection after its tilt, including the 20%
/// margin the viewer leaves around it. The result is clamped to the page.
pub(super) fn focus_view_for_selection(
    rect: NormRect,
    tilt_degrees: f32,
    page_aspect: f32,
) -> NormRect {
    let bounds = rotated_norm_bounds(rect, tilt_degrees, page_aspect);
    let margin_x = bounds.w * SELECTION_VIEW_MARGIN;
    let margin_y = bounds.h * SELECTION_VIEW_MARGIN;
    clamp_page_view(NormRect {
        x: bounds.x - margin_x,
        y: bounds.y - margin_y,
        w: bounds.w + margin_x * 2.0,
        h: bounds.h + margin_y * 2.0,
    })
}

fn rotated_norm_bounds(rect: NormRect, tilt_degrees: f32, page_aspect: f32) -> NormRect {
    if tilt_degrees.abs() < 0.01 || rect.w <= 0.0 || rect.h <= 0.0 {
        return rect;
    }
    let aspect = if page_aspect.is_finite() && page_aspect > 0.0 {
        page_aspect
    } else {
        1.0
    };
    let theta = tilt_degrees.to_radians();
    let cos = theta.cos().abs();
    let sin = theta.sin().abs();
    let width = rect.w * aspect;
    let height = rect.h;
    let rotated_width = width * cos + height * sin;
    let rotated_height = width * sin + height * cos;
    let center_x = rect.x + rect.w / 2.0;
    let center_y = rect.y + rect.h / 2.0;
    NormRect {
        x: center_x - (rotated_width / aspect) / 2.0,
        y: center_y - rotated_height / 2.0,
        w: rotated_width / aspect,
        h: rotated_height,
    }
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
