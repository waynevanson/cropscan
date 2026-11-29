use super::*;

impl CropScanApp {
    pub(super) fn crop_at(&self, position: Point<Pixels>) -> Option<u64> {
        let point = self.normalised_at(position, false)?;
        let document_id = self.current_document_id?;

        innermost_crop_id(
            self.crops.iter().filter_map(|crop| {
                (crop.document_id == document_id && crop.page == self.current_page)
                    .then_some((crop.id, crop.effective_rect()))
            }),
            point,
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
        let innermost_area = self.normalised_at(position, false).and_then(|point| {
            self.crops
                .iter()
                .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
                .filter(|crop| rect_contains_point(crop.effective_rect(), point))
                .map(|crop| rect_area(crop.effective_rect()))
                .min_by(f32::total_cmp)
        });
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
                let center = crop_handle_center(crop_bounds, handle);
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

    pub(super) fn snap_targets(&self, exclude: Option<u64>) -> (Vec<f32>, Vec<f32>) {
        let mut xs = vec![0.0, 1.0];
        let mut ys = vec![0.0, 1.0];
        let Some(document_id) = self.current_document_id else {
            return (xs, ys);
        };

        for crop in &self.crops {
            if crop.document_id != document_id
                || crop.page != self.current_page
                || Some(crop.id) == exclude
            {
                continue;
            }
            let effective = crop.effective_rect();
            xs.push(effective.x);
            xs.push(effective.x + effective.w);
            ys.push(effective.y);
            ys.push(effective.y + effective.h);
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
        if self.active_move.is_some() {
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
        thumbnail_source_from_image(image, rect)
    }
}

pub(super) fn crop_handle_center(bounds: Bounds<Pixels>, handle: CropHandle) -> Point<Pixels> {
    match handle {
        CropHandle::TopLeft => Point::new(bounds.left(), bounds.top()),
        CropHandle::Top => bounds.top_center(),
        CropHandle::TopRight => bounds.top_right(),
        CropHandle::Right => bounds.right_center(),
        CropHandle::BottomRight => bounds.bottom_right(),
        CropHandle::Bottom => bounds.bottom_center(),
        CropHandle::BottomLeft => bounds.bottom_left(),
        CropHandle::Left => bounds.left_center(),
    }
}

pub(super) fn paint_crop_handles(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    paint_handles(window, bounds, color, &CropHandle::ALL);
}

pub(super) fn paint_selection_handles(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    paint_handles(window, bounds, color, &CropHandle::ALL);
}

fn paint_handles(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla, handles: &[CropHandle]) {
    let size = px(10.0);
    let half = px(5.0);
    for &handle in handles {
        let center = crop_handle_center(bounds, handle);
        let handle_bounds = Bounds::new(
            Point::new(center.x - half, center.y - half),
            gpui::size(size, size),
        );
        window.paint_quad(fill(handle_bounds, gpui::white()));
        window.paint_quad(outline(handle_bounds, color, BorderStyle::Solid));
    }
}

pub(super) fn rect_area(rect: NormRect) -> f32 {
    rect.w.max(0.0) * rect.h.max(0.0)
}

pub(super) fn rect_contains_point(rect: NormRect, point: NormPoint) -> bool {
    point.x >= rect.x
        && point.x <= rect.x + rect.w
        && point.y >= rect.y
        && point.y <= rect.y + rect.h
}

/// Picks the smallest rectangle containing the point, so a selection nested
/// inside another one is the one that receives hover, resize, and right-click
/// input. Ties go to the most recently created selection.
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
