use super::*;

impl CropScanApp {
    pub(super) fn begin_selection_pan(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(viewer_bounds) = *self.selection_viewer_bounds.borrow() else {
            return;
        };
        let Some(render) = self.detail_render(id) else {
            return;
        };
        let size = render.size(0);
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return;
        }
        let detail_aspect = size.width.0 as f32 / size.height.0 as f32;
        let image_bounds = contained_bounds(viewer_bounds, detail_aspect);
        if !image_bounds.contains(&position) {
            return;
        }
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        let image_aspect = detail_aspect;

        self.selection_pan = Some(SelectionPanDrag {
            crop_id: id,
            start: position,
            base: crop.rect,
            effective: crop.effective_rect(),
            image_aspect,
        });
        self.status = "Drag to move the image and change the selection zone.".into();
        cx.notify();
    }

    pub(super) fn selection_handle_at(
        &self,
        id: u64,
        position: Point<Pixels>,
    ) -> Option<CropHandle> {
        let viewer_bounds = (*self.selection_viewer_bounds.borrow())?;
        let render = self.detail_render(id)?;
        let size = render.size(0);
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return None;
        }
        let image_aspect = size.width.0 as f32 / size.height.0 as f32;
        let image_bounds = contained_bounds(viewer_bounds, image_aspect);
        const HIT_RADIUS: f32 = 12.0;
        let mut best: Option<(CropHandle, f32)> = None;
        for handle in CropHandle::ALL {
            let center = rotated_handle_center(image_bounds, 0.0, handle);
            let dx = position.x.as_f32() - center.x.as_f32();
            let dy = position.y.as_f32() - center.y.as_f32();
            if dx.abs() > HIT_RADIUS || dy.abs() > HIT_RADIUS {
                continue;
            }
            let distance = dx * dx + dy * dy;
            if best.is_none_or(|(_, best_distance)| distance < best_distance) {
                best = Some((handle, distance));
            }
        }
        best.map(|(handle, _)| handle)
    }

    pub(super) fn begin_selection_view_drag(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(handle) = self.selection_handle_at(id, position) else {
            self.begin_selection_pan(id, position, cx);
            return;
        };
        let Some(render) = self.detail_render(id) else {
            return;
        };
        let size = render.size(0);
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return;
        }
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        let detail_aspect = size.width.0 as f32 / size.height.0 as f32;
        let image_aspect = detail_aspect;
        let quarter_turns = crop.transform.quarter_turns;
        let rotation = crop.transform.tilt_degrees;
        self.selection_pan = None;
        self.selection_handle_hover = Some(handle);
        self.selection_resize = Some(SelectionResize {
            crop_id: id,
            handle,
            page_handle: view_handle_in_page(handle, quarter_turns),
            start: position,
            effective: crop.effective_rect(),
            image_aspect,
            quarter_turns,
            rotation,
        });
        self.status =
            "Drag an edge or corner to resize; drag past the viewer to reach a page edge.".into();
        cx.notify();
    }

    pub(super) fn update_selection_resize(
        &mut self,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = self.selection_resize else {
            return;
        };
        let Some(viewer_bounds) = *self.selection_viewer_bounds.borrow() else {
            return;
        };
        let image_bounds = contained_bounds(viewer_bounds, resize.image_aspect);
        let image_width = image_bounds.size.width.as_f32().max(1.0);
        let image_height = image_bounds.size.height.as_f32().max(1.0);
        let fraction_x = (position.x - resize.start.x).as_f32() / image_width;
        let fraction_y = (position.y - resize.start.y).as_f32() / image_height;
        if fraction_x.abs() < 0.0001 && fraction_y.abs() < 0.0001 {
            return;
        }
        let delta = selection_resize_delta(
            resize.quarter_turns,
            fraction_x,
            fraction_y,
            resize.effective.w,
            resize.effective.h,
        );
        let (min_width, min_height) = self.minimum_crop_fraction();
        let Some(index) = self.crops.iter().position(|crop| crop.id == resize.crop_id) else {
            return;
        };
        let page_aspect = self
            .page_aspect_for(self.crops[index].document_id, self.crops[index].page)
            .unwrap_or(1.0);
        let rect = resized_rotated_rect_local(
            resize.effective,
            resize.page_handle,
            delta,
            min_width,
            min_height,
            resize.rotation,
            page_aspect,
        );
        let rect = if resize.rotation.abs() < 0.01 {
            pinned_to_page_edge(
                rect,
                resize.handle,
                resize.quarter_turns,
                viewer_bounds,
                position,
            )
        } else {
            rect
        };
        if self.crops[index].rect == rect && (self.crops[index].transform.zoom - 1.0).abs() < 0.0001
        {
            return;
        }

        self.crops[index].rect = rect;
        self.crops[index].transform.zoom = 1.0;
        let (document_id, page) = (self.crops[index].document_id, self.crops[index].page);
        let fast_preview = self.crops[index].transform.tilt_degrees.abs() < 0.01
            && self.crops[index].transform.quarter_turns.is_multiple_of(4)
            && self.page_render_for(document_id, page).is_some();
        if !fast_preview {
            let rotation = self.crops[index].transform.tilt_degrees;
            let thumb_source = self.make_thumbnail_source(document_id, page, rect, rotation);
            if let Some(thumb_source) = thumb_source {
                self.crops[index].thumb_source = Some(thumb_source);
            }
            self.rebuild_crop_thumbnail(resize.crop_id);
        }
        cx.notify();
    }

    pub(super) fn finish_selection_resize(&mut self, cx: &mut Context<Self>) {
        let Some(resize) = self.selection_resize.take() else {
            return;
        };
        self.selection_handle_hover = None;
        let Some(crop) = self.crops.iter().find(|crop| crop.id == resize.crop_id) else {
            return;
        };
        let effective = crop.effective_rect();
        let thumb_source = self.make_thumbnail_source(
            crop.document_id,
            crop.page,
            effective,
            crop.transform.tilt_degrees,
        );
        if let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == resize.crop_id) {
            crop.thumb_source = thumb_source;
        }
        self.finish_zone_edit(resize.crop_id, cx);
        self.status = "Resized the selection zone.".into();
        self.mark_dirty(cx);
    }

    pub(super) fn finish_selection_view_drag(&mut self, cx: &mut Context<Self>) {
        if self.selection_resize.is_some() {
            self.finish_selection_resize(cx);
        } else {
            self.finish_selection_pan(cx);
        }
    }

    pub(super) fn update_selection_pan(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(pan) = self.selection_pan else {
            return;
        };
        let Some(viewer_bounds) = *self.selection_viewer_bounds.borrow() else {
            return;
        };
        let image_bounds = contained_bounds(viewer_bounds, pan.image_aspect);
        let image_width = image_bounds.size.width.as_f32().max(1.0);
        let image_height = image_bounds.size.height.as_f32().max(1.0);
        let fraction_x = (position.x - pan.start.x).as_f32() / image_width;
        let fraction_y = (position.y - pan.start.y).as_f32() / image_height;
        let Some(index) = self.crops.iter().position(|crop| crop.id == pan.crop_id) else {
            return;
        };
        let turns = self.crops[index].transform.quarter_turns;
        let rotation = self.crops[index].transform.tilt_degrees;
        let local_delta = selection_pan_delta(
            turns,
            fraction_x,
            fraction_y,
            pan.effective.w,
            pan.effective.h,
        );
        let page_aspect = self
            .page_aspect_for(self.crops[index].document_id, self.crops[index].page)
            .unwrap_or(1.0);
        let delta = local_delta_to_page(local_delta, rotation, page_aspect);
        let moved_effective = moved_rect(pan.effective, delta);
        let applied = NormPoint {
            x: moved_effective.x - pan.effective.x,
            y: moved_effective.y - pan.effective.y,
        };
        let moved_base = moved_rect(pan.base, applied);
        if moved_base == self.crops[index].rect {
            return;
        }

        self.crops[index].rect = moved_base;
        let (document_id, page) = (self.crops[index].document_id, self.crops[index].page);
        let fast_preview = self.crops[index].transform.tilt_degrees.abs() < 0.01
            && self.crops[index].transform.quarter_turns.is_multiple_of(4)
            && self.page_render_for(document_id, page).is_some();
        if !fast_preview {
            let effective = self.crops[index].effective_rect();
            let rotation = self.crops[index].transform.tilt_degrees;
            let thumb_source = self.make_thumbnail_source(document_id, page, effective, rotation);
            if let Some(thumb_source) = thumb_source {
                self.crops[index].thumb_source = Some(thumb_source);
            }
            self.rebuild_crop_thumbnail(pan.crop_id);
        }
        cx.notify();
    }

    pub(super) fn finish_selection_pan(&mut self, cx: &mut Context<Self>) {
        let Some(pan) = self.selection_pan.take() else {
            return;
        };
        let Some(crop) = self.crops.iter().find(|crop| crop.id == pan.crop_id) else {
            return;
        };
        let effective = crop.effective_rect();
        let thumb_source = self.make_thumbnail_source(
            crop.document_id,
            crop.page,
            effective,
            crop.transform.tilt_degrees,
        );
        if let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == pan.crop_id) {
            crop.thumb_source = thumb_source;
        }
        self.finish_zone_edit(pan.crop_id, cx);
        self.status = "Moved the selection zone.".into();
        self.mark_dirty(cx);
    }

    pub(super) fn on_selection_pan_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selection_pan.is_some() {
            self.update_selection_pan(event.position, cx);
            return;
        }
        if self.selection_resize.is_some() {
            self.update_selection_resize(event.position, cx);
            return;
        }

        let hovered = self
            .open_selection
            .and_then(|id| self.selection_handle_at(id, event.position));
        if hovered != self.selection_handle_hover {
            self.selection_handle_hover = hovered;
            cx.notify();
        }
    }
}
