use super::*;

impl CropScanApp {
    pub(super) fn crop_at(&self, position: Point<Pixels>) -> Option<u64> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        let document_id = self.current_document_id?;

        innermost_rotated_crop_id(
            self.crops
                .iter()
                .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
                .map(|crop| {
                    (
                        crop.id,
                        norm_to_bounds(image, crop.effective_rect()),
                        crop.transform.tilt_degrees,
                        rect_area(crop.effective_rect()),
                    )
                }),
            position,
        )
    }

    pub(super) fn crop_handle_at(&self, position: Point<Pixels>) -> Option<(u64, CropHandle)> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        let document_id = self.current_document_id?;
        let x = position.x.as_f32();
        let y = position.y.as_f32();
        const HIT_RADIUS: f32 = 10.0;
        let innermost_area = self
            .crops
            .iter()
            .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
            .filter(|crop| {
                point_in_rotated_bounds(
                    position,
                    norm_to_bounds(image, crop.effective_rect()),
                    crop.transform.tilt_degrees,
                )
            })
            .map(|crop| rect_area(crop.effective_rect()))
            .min_by(f32::total_cmp);
        let mut best: Option<(u64, CropHandle, f32, f32)> = None;

        for crop in self.crops.iter().rev() {
            if crop.document_id != document_id || crop.page != self.current_page {
                continue;
            }
            let effective = crop.effective_rect();
            let crop_bounds = norm_to_bounds(image, effective);
            let area = rect_area(effective);
            // A handle from a selection that contains the innermost selection
            // must not steal the pointer from the selection under it.
            if innermost_area.is_some_and(|innermost| area > innermost) {
                continue;
            }
            for handle in CropHandle::ALL {
                let center =
                    rotated_handle_center(crop_bounds, crop.transform.tilt_degrees, handle);
                let dx = x - center.x.as_f32();
                let dy = y - center.y.as_f32();
                if dx.abs() > HIT_RADIUS || dy.abs() > HIT_RADIUS {
                    continue;
                }

                let distance = dx * dx + dy * dy;
                let replace = match best {
                    None => true,
                    Some((best_id, _, best_area, best_distance)) => {
                        area < best_area
                            || (area == best_area
                                && (distance < best_distance
                                    || (distance == best_distance && crop.id > best_id)))
                    }
                };
                if replace {
                    best = Some((crop.id, handle, area, distance));
                }
            }
        }
        best.map(|(id, handle, _, _)| (id, handle))
    }

    pub(super) fn crop_rotation_handle_at(&self, position: Point<Pixels>) -> Option<u64> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        let document_id = self.current_document_id?;
        const HIT_RADIUS: f32 = 12.0;
        let mut best: Option<(u64, f32)> = None;

        for crop in self.crops.iter().rev() {
            if crop.document_id != document_id || crop.page != self.current_page {
                continue;
            }
            let crop_bounds = norm_to_bounds(image, crop.effective_rect());
            let center = rotation_handle_center(crop_bounds, crop.transform.tilt_degrees);
            let dx = position.x.as_f32() - center.x.as_f32();
            let dy = position.y.as_f32() - center.y.as_f32();
            let handle_distance =
                (dx.abs() <= HIT_RADIUS && dy.abs() <= HIT_RADIUS).then_some(dx * dx + dy * dy);
            let corner_distance = outside_corner_rotation_distance(
                position,
                crop_bounds,
                crop.transform.tilt_degrees,
            );
            let distance = match (handle_distance, corner_distance) {
                (Some(handle), Some(corner)) => Some(handle.min(corner)),
                (handle, corner) => handle.or(corner),
            };
            let Some(distance) = distance else {
                continue;
            };
            if best.is_none_or(|(_, best_distance)| distance < best_distance) {
                best = Some((crop.id, distance));
            }
        }
        best.map(|(id, _)| id)
    }

    pub(super) fn snap_targets(&self, exclude: Option<u64>) -> (Vec<f32>, Vec<f32>) {
        let mut xs = vec![0.0, 1.0];
        let mut ys = vec![0.0, 1.0];
        let Some(document_id) = self.current_document_id else {
            return (xs, ys);
        };
        let Some(bounds) = *self.canvas_bounds.borrow() else {
            return (xs, ys);
        };
        let Some(aspect) = self.current_page_aspect() else {
            return (xs, ys);
        };
        let image = fit_bounds(bounds, aspect);

        for crop in &self.crops {
            if crop.document_id != document_id
                || crop.page != self.current_page
                || Some(crop.id) == exclude
            {
                continue;
            }
            let crop_bounds = norm_to_bounds(image, crop.effective_rect());
            let visual = rotated_bounds(rotated_bounds_corners(
                crop_bounds,
                crop.transform.tilt_degrees,
            ));
            xs.push((visual.left() - image.left()).as_f32() / image.size.width.as_f32());
            xs.push((visual.right() - image.left()).as_f32() / image.size.width.as_f32());
            ys.push((visual.top() - image.top()).as_f32() / image.size.height.as_f32());
            ys.push((visual.bottom() - image.top()).as_f32() / image.size.height.as_f32());
        }
        (xs, ys)
    }

    pub(super) fn snap_thresholds(&self) -> (f32, f32) {
        let Some(bounds) = *self.canvas_bounds.borrow() else {
            return (0.0, 0.0);
        };
        let Some(aspect) = self.current_page_aspect() else {
            return (0.0, 0.0);
        };
        let image = fit_bounds(bounds, aspect);
        (
            8.0 / image.size.width.as_f32().max(1.0),
            8.0 / image.size.height.as_f32().max(1.0),
        )
    }

    pub(super) fn pointer_outside_page(&self, position: Point<Pixels>) -> bool {
        let Some(bounds) = *self.canvas_bounds.borrow() else {
            return true;
        };
        let Some(aspect) = self.current_page_aspect() else {
            return true;
        };
        !fit_bounds(bounds, aspect).contains(&position)
    }

    pub(super) fn minimum_crop_fraction(&self) -> (f32, f32) {
        self.page_preview
            .as_ref()
            .map(|preview| {
                let width = preview.bitmap.width().max(1) as f32;
                let height = preview.bitmap.height().max(1) as f32;
                (8.0 / width, 8.0 / height)
            })
            .unwrap_or((0.005, 0.005))
    }

    pub(super) fn page_cursor(&self) -> CursorStyle {
        if self.active_rotate.is_some() || self.hover_rotate.is_some() {
            // GPUI has no dedicated rotate cursor. Its curved-arrow drag-link
            // cursor reads as a rotation affordance on the supported platforms.
            CursorStyle::DragLink
        } else if self.active_move.is_some() {
            CursorStyle::ClosedHand
        } else if let Some(resize) = self.active_resize {
            resize.handle.cursor()
        } else if let Some((_, handle)) = self.hover_handle {
            handle.cursor()
        } else if self.hover_crop.is_some() {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Crosshair
        }
    }

    pub(super) fn normalised_raw(&self, position: Point<Pixels>) -> Option<NormPoint> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        Some(NormPoint {
            x: (position.x - image.left()) / image.size.width,
            y: (position.y - image.top()) / image.size.height,
        })
    }

    pub(super) fn normalised_at(&self, position: Point<Pixels>, clamp: bool) -> Option<NormPoint> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        if !clamp && !image.contains(&position) {
            return None;
        }

        let x = (position.x - image.left()) / image.size.width;
        let y = (position.y - image.top()) / image.size.height;

        if clamp {
            Some(NormPoint {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            })
        } else if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
            Some(NormPoint { x, y })
        } else {
            None
        }
    }

    pub(super) fn current_page_aspect(&self) -> Option<f32> {
        if let Some((width, height)) = self
            .active_document()
            .and_then(|document| document.page_sizes.get(self.current_page))
            && *width > 0.0
            && *height > 0.0
        {
            return Some(width / height);
        }

        self.page_preview
            .as_ref()
            .map(|preview| preview.bitmap.width() as f32 / preview.bitmap.height().max(1) as f32)
    }

    pub(super) fn page_render_for(
        &self,
        document_id: u64,
        page: usize,
    ) -> Option<Arc<RenderImage>> {
        if self.current_document_id == Some(document_id) && self.current_page == page {
            return self
                .page_preview
                .as_ref()
                .map(|preview| preview.render.clone());
        }
        self.selection_page_preview
            .as_ref()
            .filter(|preview| preview.document_id == document_id && preview.page == page)
            .map(|preview| preview.render.clone())
    }

    pub(super) fn make_thumbnail_source(
        &self,
        document_id: u64,
        page: usize,
        rect: NormRect,
        rotation_degrees: f32,
    ) -> Option<ThumbSource> {
        let image = if self.current_document_id == Some(document_id) && self.current_page == page {
            self.page_preview.as_ref().map(|preview| &preview.bitmap)
        } else {
            None
        }
        .or_else(|| {
            self.selection_page_preview
                .as_ref()
                .filter(|preview| preview.document_id == document_id && preview.page == page)
                .map(|preview| &preview.bitmap)
        })?;
        thumbnail_source_from_image(image, rect, rotation_degrees)
    }

    pub(super) fn page_aspect_for(&self, document_id: u64, page: usize) -> Option<f32> {
        self.documents
            .iter()
            .find(|document| document.id == document_id)
            .and_then(|document| document.page_sizes.get(page))
            .and_then(|(width, height)| (*width > 0.0 && *height > 0.0).then_some(width / height))
            .or_else(|| {
                self.selection_page_preview
                    .as_ref()
                    .filter(|preview| preview.document_id == document_id && preview.page == page)
                    .map(|preview| {
                        preview.bitmap.width() as f32 / preview.bitmap.height().max(1) as f32
                    })
            })
    }
}

const ROTATION_HANDLE_OFFSET: f32 = 26.0;
const ROTATION_CORNER_RADIUS: f32 = 20.0;

pub(super) fn rotated_bounds_corners(bounds: Bounds<Pixels>, degrees: f32) -> [Point<Pixels>; 4] {
    let center = bounds.center();
    let half_width = bounds.size.width.as_f32() / 2.0;
    let half_height = bounds.size.height.as_f32() / 2.0;
    let theta = degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    let rotate = |x: f32, y: f32| {
        Point::new(
            px(center.x.as_f32() + x * cos - y * sin),
            px(center.y.as_f32() + x * sin + y * cos),
        )
    };
    [
        rotate(-half_width, -half_height),
        rotate(half_width, -half_height),
        rotate(half_width, half_height),
        rotate(-half_width, half_height),
    ]
}

pub(super) fn rotated_bounds(corners: [Point<Pixels>; 4]) -> Bounds<Pixels> {
    let min_x = corners
        .iter()
        .map(|point| point.x.as_f32())
        .fold(f32::INFINITY, f32::min);
    let min_y = corners
        .iter()
        .map(|point| point.y.as_f32())
        .fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|point| point.x.as_f32())
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|point| point.y.as_f32())
        .fold(f32::NEG_INFINITY, f32::max);
    Bounds::new(
        Point::new(px(min_x), px(min_y)),
        gpui::size(px(max_x - min_x), px(max_y - min_y)),
    )
}

pub(super) fn point_in_rotated_bounds(
    point: Point<Pixels>,
    bounds: Bounds<Pixels>,
    degrees: f32,
) -> bool {
    let center = bounds.center();
    let dx = point.x.as_f32() - center.x.as_f32();
    let dy = point.y.as_f32() - center.y.as_f32();
    let theta = degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    let local_x = dx * cos + dy * sin;
    let local_y = -dx * sin + dy * cos;
    local_x.abs() <= bounds.size.width.as_f32() / 2.0
        && local_y.abs() <= bounds.size.height.as_f32() / 2.0
}

pub(super) fn rotated_handle_center(
    bounds: Bounds<Pixels>,
    degrees: f32,
    handle: CropHandle,
) -> Point<Pixels> {
    let half_width = bounds.size.width.as_f32() / 2.0;
    let half_height = bounds.size.height.as_f32() / 2.0;
    let (x, y) = match handle {
        CropHandle::TopLeft => (-half_width, -half_height),
        CropHandle::Top => (0.0, -half_height),
        CropHandle::TopRight => (half_width, -half_height),
        CropHandle::Right => (half_width, 0.0),
        CropHandle::BottomRight => (half_width, half_height),
        CropHandle::Bottom => (0.0, half_height),
        CropHandle::BottomLeft => (-half_width, half_height),
        CropHandle::Left => (-half_width, 0.0),
    };
    rotated_point(bounds.center(), x, y, degrees)
}

pub(super) fn rotation_handle_center(bounds: Bounds<Pixels>, degrees: f32) -> Point<Pixels> {
    rotated_point(
        bounds.center(),
        0.0,
        -bounds.size.height.as_f32() / 2.0 - ROTATION_HANDLE_OFFSET,
        degrees,
    )
}

/// Returns the squared distance from a point just outside one of the selection's
/// corners, so the corner itself can be used as a rotation affordance.
pub(super) fn outside_corner_rotation_distance(
    point: Point<Pixels>,
    bounds: Bounds<Pixels>,
    degrees: f32,
) -> Option<f32> {
    if point_in_rotated_bounds(point, bounds, degrees) {
        return None;
    }

    let radius_squared = ROTATION_CORNER_RADIUS * ROTATION_CORNER_RADIUS;
    [
        CropHandle::TopLeft,
        CropHandle::TopRight,
        CropHandle::BottomRight,
        CropHandle::BottomLeft,
    ]
    .into_iter()
    .filter_map(|handle| {
        let corner = rotated_handle_center(bounds, degrees, handle);
        let dx = point.x.as_f32() - corner.x.as_f32();
        let dy = point.y.as_f32() - corner.y.as_f32();
        let distance = dx * dx + dy * dy;
        (distance <= radius_squared).then_some(distance)
    })
    .min_by(f32::total_cmp)
}

fn rotated_point(center: Point<Pixels>, x: f32, y: f32, degrees: f32) -> Point<Pixels> {
    let theta = degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    Point::new(
        px(center.x.as_f32() + x * cos - y * sin),
        px(center.y.as_f32() + x * sin + y * cos),
    )
}

pub(super) fn paint_crop_handles(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    degrees: f32,
    color: Hsla,
) {
    paint_handles(window, bounds, degrees, color, &CropHandle::ALL);
    paint_rotation_handle(window, bounds, degrees, color);
}

pub(super) fn paint_selection_handles(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    paint_handles(window, bounds, 0.0, color, &CropHandle::ALL);
}

fn paint_handles(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    degrees: f32,
    color: Hsla,
    handles: &[CropHandle],
) {
    let size = px(10.0);
    let half = px(5.0);
    for &handle in handles {
        let center = rotated_handle_center(bounds, degrees, handle);
        let handle_bounds = Bounds::new(
            Point::new(center.x - half, center.y - half),
            gpui::size(size, size),
        );
        window.paint_quad(fill(handle_bounds, gpui::white()));
        window.paint_quad(outline(handle_bounds, color, BorderStyle::Solid));
    }
}

fn paint_rotation_handle(window: &mut Window, bounds: Bounds<Pixels>, degrees: f32, color: Hsla) {
    let top = rotated_handle_center(bounds, degrees, CropHandle::Top);
    let center = rotation_handle_center(bounds, degrees);
    let mut line = PathBuilder::stroke(px(1.0));
    line.move_to(top);
    line.line_to(center);
    if let Ok(path) = line.build() {
        window.paint_path(path, color.opacity(0.85));
    }

    let radius = px(6.0);
    let handle_bounds = Bounds::new(
        Point::new(center.x - radius, center.y - radius),
        gpui::size(radius * 2.0, radius * 2.0),
    );
    window.paint_quad(fill(handle_bounds, gpui::white()));
    window.paint_quad(outline(handle_bounds, color, BorderStyle::Solid));
}

pub(super) fn rect_area(rect: NormRect) -> f32 {
    rect.w.max(0.0) * rect.h.max(0.0)
}

pub(super) fn innermost_rotated_crop_id(
    crops: impl IntoIterator<Item = (u64, Bounds<Pixels>, f32, f32)>,
    point: Point<Pixels>,
) -> Option<u64> {
    let mut best: Option<(u64, f32)> = None;
    for (id, bounds, degrees, area) in crops {
        if !point_in_rotated_bounds(point, bounds, degrees) {
            continue;
        }
        let replace = match best {
            None => true,
            Some((best_id, best_area)) => area < best_area || (area == best_area && id > best_id),
        };
        if replace {
            best = Some((id, area));
        }
    }
    best.map(|(id, _)| id)
}

#[cfg(test)]
pub(super) fn rect_contains_point(rect: NormRect, point: NormPoint) -> bool {
    point.x >= rect.x
        && point.x <= rect.x + rect.w
        && point.y >= rect.y
        && point.y <= rect.y + rect.h
}

/// Picks the smallest rectangle containing the point, so a selection nested
/// inside another one is the one that receives hover, resize, and right-click
/// input. Ties go to the most recently created selection.
#[cfg(test)]
pub(super) fn innermost_crop_id(
    crops: impl IntoIterator<Item = (u64, NormRect)>,
    point: NormPoint,
) -> Option<u64> {
    let mut best: Option<(u64, f32)> = None;
    for (id, rect) in crops {
        if !rect_contains_point(rect, point) {
            continue;
        }
        let area = rect_area(rect);
        let replace = match best {
            None => true,
            Some((best_id, best_area)) => area < best_area || (area == best_area && id > best_id),
        };
        if replace {
            best = Some((id, area));
        }
    }
    best.map(|(id, _)| id)
}

pub(super) fn resized_rect(
    original: NormRect,
    handle: CropHandle,
    delta: NormPoint,
    min_width: f32,
    min_height: f32,
) -> NormRect {
    let mut x0 = original.x;
    let mut y0 = original.y;
    let mut x1 = original.x + original.w;
    let mut y1 = original.y + original.h;

    if handle.moves_left() {
        x0 = (x0 + delta.x).clamp(0.0, (x1 - min_width).max(0.0));
    }
    if handle.moves_right() {
        x1 = (x1 + delta.x).clamp((x0 + min_width).min(1.0), 1.0);
    }
    if handle.moves_top() {
        y0 = (y0 + delta.y).clamp(0.0, (y1 - min_height).max(0.0));
    }
    if handle.moves_bottom() {
        y1 = (y1 + delta.y).clamp((y0 + min_height).min(1.0), 1.0);
    }

    NormRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

pub(super) fn resized_rotated_rect(
    original: NormRect,
    handle: CropHandle,
    page_delta: NormPoint,
    min_width: f32,
    min_height: f32,
    rotation_degrees: f32,
    page_aspect: f32,
) -> NormRect {
    let local_delta = page_delta_to_local(page_delta, rotation_degrees, page_aspect);
    resized_rotated_rect_local(
        original,
        handle,
        local_delta,
        min_width,
        min_height,
        rotation_degrees,
        page_aspect,
    )
}

fn page_delta_to_local(
    page_delta: NormPoint,
    rotation_degrees: f32,
    page_aspect: f32,
) -> NormPoint {
    let aspect = if page_aspect.is_finite() && page_aspect > 0.0 {
        page_aspect
    } else {
        1.0
    };
    let theta = rotation_degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    let dx = page_delta.x;
    let dy = page_delta.y / aspect;
    NormPoint {
        x: dx * cos + dy * sin,
        y: (-dx * sin + dy * cos) * aspect,
    }
}

/// Resizes a rotated selection using a delta expressed in the selection's own
/// (unrotated) axes. The opposite edge stays fixed in page space.
pub(super) fn resized_rotated_rect_local(
    original: NormRect,
    handle: CropHandle,
    local_delta: NormPoint,
    min_width: f32,
    min_height: f32,
    rotation_degrees: f32,
    page_aspect: f32,
) -> NormRect {
    if rotation_degrees.abs() < 0.01 {
        return resized_rect(original, handle, local_delta, min_width, min_height);
    }
    if original.w <= 0.0 || original.h <= 0.0 {
        return original;
    }
    let aspect = if page_aspect.is_finite() && page_aspect > 0.0 {
        page_aspect
    } else {
        1.0
    };

    // Work with a page width of 1 so the selection's pixel height is h/aspect.
    let width = original.w;
    let height = original.h / aspect;
    let dx = local_delta.x;
    let dy = local_delta.y / aspect;
    let min_width = min_width.max(0.0);
    let min_height = (min_height / aspect).max(0.0);

    let mut left = 0.0;
    let mut right = width;
    let mut top = 0.0;
    let mut bottom = height;
    if handle.moves_left() {
        left = dx.min(right - min_width);
    }
    if handle.moves_right() {
        right = (width + dx).max(left + min_width);
    }
    if handle.moves_top() {
        top = dy.min(bottom - min_height);
    }
    if handle.moves_bottom() {
        bottom = (height + dy).max(top + min_height);
    }

    let new_width = (right - left).max(min_width);
    let new_height = (bottom - top).max(min_height);
    let local_center_x = (left + right) / 2.0 - width / 2.0;
    let local_center_y = (top + bottom) / 2.0 - height / 2.0;
    let theta = rotation_degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    let page_center_x = local_center_x * cos - local_center_y * sin;
    let page_center_y = local_center_x * sin + local_center_y * cos;

    let center_x = original.x + original.w / 2.0 + page_center_x;
    let center_y = original.y + original.h / 2.0 + page_center_y * aspect;
    let new_height = new_height * aspect;
    moved_rect(
        NormRect {
            x: center_x - new_width / 2.0,
            y: center_y - new_height / 2.0,
            w: new_width,
            h: new_height,
        },
        NormPoint::default(),
    )
}

pub(super) fn moved_rect(original: NormRect, delta: NormPoint) -> NormRect {
    let max_x = (1.0 - original.w).max(0.0);
    let max_y = (1.0 - original.h).max(0.0);
    NormRect {
        x: (original.x + delta.x).clamp(0.0, max_x),
        y: (original.y + delta.y).clamp(0.0, max_y),
        w: original.w,
        h: original.h,
    }
}

pub(super) fn selection_pan_delta(
    quarter_turns: u8,
    fraction_x: f32,
    fraction_y: f32,
    selection_width: f32,
    selection_height: f32,
) -> NormPoint {
    let x = fraction_x * selection_width;
    let y = fraction_y * selection_height;
    match quarter_turns % 4 {
        1 => NormPoint { x: -y, y: x },
        2 => NormPoint { x, y },
        3 => NormPoint { x: y, y: -x },
        _ => NormPoint { x: -x, y: -y },
    }
}

pub(super) fn selection_resize_delta(
    quarter_turns: u8,
    fraction_x: f32,
    fraction_y: f32,
    selection_width: f32,
    selection_height: f32,
) -> NormPoint {
    let turns = quarter_turns % 4;
    // Odd quarter turns swap the viewer's width and height relative to the
    // page-space selection.
    let (view_width, view_height) = if turns.is_multiple_of(2) {
        (selection_width, selection_height)
    } else {
        (selection_height, selection_width)
    };
    let x = fraction_x * view_width;
    let y = fraction_y * view_height;
    match turns {
        1 => NormPoint { x: y, y: -x },
        2 => NormPoint { x: -x, y: -y },
        3 => NormPoint { x: -y, y: x },
        _ => NormPoint { x, y },
    }
}

/// When a resize drag leaves the viewer, the image is already zoomed in far
/// enough that the page edge may be off-screen. Treat the drag as reaching the
/// page edge in that direction so the selection can still be taken all the way
/// to the edge of the image.
pub(super) fn pinned_to_page_edge(
    rect: NormRect,
    view_handle: CropHandle,
    quarter_turns: u8,
    viewer: Bounds<Pixels>,
    position: Point<Pixels>,
) -> NormRect {
    let mut x0 = rect.x;
    let mut y0 = rect.y;
    let mut x1 = rect.x + rect.w;
    let mut y1 = rect.y + rect.h;

    let pin_view_side =
        |side: CropHandle, x0: &mut f32, y0: &mut f32, x1: &mut f32, y1: &mut f32| {
            match view_handle_in_page(side, quarter_turns) {
                CropHandle::Left => *x0 = 0.0,
                CropHandle::Right => *x1 = 1.0,
                CropHandle::Top => *y0 = 0.0,
                CropHandle::Bottom => *y1 = 1.0,
                _ => {}
            }
        };

    if view_handle.moves_left() && position.x < viewer.left() {
        pin_view_side(CropHandle::Left, &mut x0, &mut y0, &mut x1, &mut y1);
    }
    if view_handle.moves_right() && position.x > viewer.right() {
        pin_view_side(CropHandle::Right, &mut x0, &mut y0, &mut x1, &mut y1);
    }
    if view_handle.moves_top() && position.y < viewer.top() {
        pin_view_side(CropHandle::Top, &mut x0, &mut y0, &mut x1, &mut y1);
    }
    if view_handle.moves_bottom() && position.y > viewer.bottom() {
        pin_view_side(CropHandle::Bottom, &mut x0, &mut y0, &mut x1, &mut y1);
    }

    NormRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

/// Maps a corner of the rotated selection viewer back to the corresponding
/// corner of the page-space selection rectangle.
pub(super) fn view_handle_in_page(handle: CropHandle, quarter_turns: u8) -> CropHandle {
    let mut handle = handle;
    for _ in 0..quarter_turns % 4 {
        handle = match handle {
            CropHandle::TopLeft => CropHandle::BottomLeft,
            CropHandle::Top => CropHandle::Left,
            CropHandle::TopRight => CropHandle::TopLeft,
            CropHandle::Right => CropHandle::Top,
            CropHandle::BottomRight => CropHandle::TopRight,
            CropHandle::Bottom => CropHandle::Right,
            CropHandle::BottomLeft => CropHandle::BottomRight,
            CropHandle::Left => CropHandle::Bottom,
        };
    }
    handle
}

pub(super) fn nearest_snap(value: f32, targets: &[f32], threshold: f32) -> Option<f32> {
    let mut best: Option<(f32, f32)> = None;
    for target in targets {
        let distance = (target - value).abs();
        if distance <= threshold && best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, *target));
        }
    }
    best.map(|(_, target)| target)
}

pub(super) fn snapped_point(point: NormPoint, snap: SnapLines<'_>) -> NormPoint {
    NormPoint {
        x: nearest_snap(point.x, snap.xs, snap.threshold_x).unwrap_or(point.x),
        y: nearest_snap(point.y, snap.ys, snap.threshold_y).unwrap_or(point.y),
    }
}

pub(super) fn snapped_resized_rect(
    rect: NormRect,
    handle: CropHandle,
    snap: SnapLines<'_>,
    min_width: f32,
    min_height: f32,
) -> NormRect {
    let mut x0 = rect.x;
    let mut y0 = rect.y;
    let mut x1 = rect.x + rect.w;
    let mut y1 = rect.y + rect.h;

    if handle.moves_left() {
        x0 = nearest_snap(x0, snap.xs, snap.threshold_x).unwrap_or(x0);
        x0 = x0.clamp(0.0, (x1 - min_width).max(0.0));
    }
    if handle.moves_right() {
        x1 = nearest_snap(x1, snap.xs, snap.threshold_x).unwrap_or(x1);
        x1 = x1.clamp((x0 + min_width).min(1.0), 1.0);
    }
    if handle.moves_top() {
        y0 = nearest_snap(y0, snap.ys, snap.threshold_y).unwrap_or(y0);
        y0 = y0.clamp(0.0, (y1 - min_height).max(0.0));
    }
    if handle.moves_bottom() {
        y1 = nearest_snap(y1, snap.ys, snap.threshold_y).unwrap_or(y1);
        y1 = y1.clamp((y0 + min_height).min(1.0), 1.0);
    }

    NormRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

pub(super) fn snapped_moved_rect(rect: NormRect, snap: SnapLines<'_>) -> NormRect {
    let delta_x = [rect.x, rect.x + rect.w]
        .into_iter()
        .filter_map(|edge| {
            nearest_snap(edge, snap.xs, snap.threshold_x).map(|target| target - edge)
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);
    let delta_y = [rect.y, rect.y + rect.h]
        .into_iter()
        .filter_map(|edge| {
            nearest_snap(edge, snap.ys, snap.threshold_y).map(|target| target - edge)
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);

    moved_rect(
        rect,
        NormPoint {
            x: delta_x,
            y: delta_y,
        },
    )
}

pub(super) fn pointer_angle(center: Point<Pixels>, position: Point<Pixels>) -> f32 {
    let dx = position.x.as_f32() - center.x.as_f32();
    let dy = position.y.as_f32() - center.y.as_f32();
    dy.atan2(dx).to_degrees()
}

pub(super) fn angle_delta(from: f32, to: f32) -> f32 {
    let mut delta = to - from;
    while delta > 180.0 {
        delta -= 360.0;
    }
    while delta <= -180.0 {
        delta += 360.0;
    }
    delta
}

pub(super) fn normalise_degrees(degrees: f32) -> f32 {
    if !degrees.is_finite() {
        return 0.0;
    }
    let mut degrees = degrees % 360.0;
    if degrees > 180.0 {
        degrees -= 360.0;
    } else if degrees <= -180.0 {
        degrees += 360.0;
    }
    (degrees * 10.0).round() / 10.0
}

pub(super) fn local_delta_to_page(
    local_delta: NormPoint,
    rotation_degrees: f32,
    page_aspect: f32,
) -> NormPoint {
    let aspect = if page_aspect.is_finite() && page_aspect > 0.0 {
        page_aspect
    } else {
        1.0
    };
    let theta = rotation_degrees.to_radians();
    let cos = theta.cos();
    let sin = theta.sin();
    let lx = local_delta.x;
    let ly = local_delta.y / aspect;
    NormPoint {
        x: lx * cos - ly * sin,
        y: (lx * sin + ly * cos) * aspect,
    }
}
