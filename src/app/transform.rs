use super::*;

impl CropScanApp {
    pub(super) fn rotate_crop(&mut self, id: u64, clockwise: bool, cx: &mut Context<Self>) {
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        if clockwise {
            crop.transform.rotate_cw();
        } else {
            crop.transform.rotate_ccw();
        }
        self.rebuild_crop_thumbnail(id);
        self.refresh_detail();
        self.status = "Updated the selection transformation.".into();
        self.mark_dirty(cx);
    }

    pub(super) fn begin_zoom_drag(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.zoom_drag_crop = Some(id);
        self.update_zoom_from_position(id, position, cx);
        cx.notify();
    }

    pub(super) fn update_zoom_from_position(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = *self.zoom_slider_bounds.borrow() else {
            return;
        };
        let width = bounds.size.width.as_f32().max(1.0);
        let fraction = ((position.x - bounds.left()).as_f32() / width).clamp(0.0, 1.0);
        let zoom = MIN_ZOOM + fraction * (MAX_ZOOM - MIN_ZOOM);
        let zoom = (zoom * 100.0).round() / 100.0;
        let Some(index) = self.crops.iter().position(|crop| crop.id == id) else {
            return;
        };
        let base = self.crops[index].rect;
        let effective = zoomed_rect(base, zoom);
        let actual_zoom = if effective.w > 0.0 {
            ((base.w / effective.w) * 100.0).round() / 100.0
        } else {
            zoom
        };
        if (self.crops[index].transform.zoom - actual_zoom).abs() < 0.001 {
            return;
        }

        self.crops[index].transform.zoom = actual_zoom;
        let (document_id, page) = (self.crops[index].document_id, self.crops[index].page);
        let thumb_source = self.make_thumbnail_source(document_id, page, effective);
        self.crops[index].thumb_source = thumb_source;
        self.rebuild_crop_thumbnail(id);
        cx.notify();
    }

    pub(super) fn finish_zoom_drag(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.zoom_drag_crop.take() else {
            return;
        };
        let zoom = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .map(|crop| crop.transform.zoom)
            .unwrap_or(1.0);
        self.finish_zone_edit(id, cx);
        self.status = format!("Selection zone set to {:.0}%.", zoom * 100.0);
        self.mark_dirty(cx);
    }

    pub(super) fn finish_zone_edit(&mut self, id: u64, cx: &mut Context<Self>) {
        let has_source = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .is_some_and(|crop| crop.thumb_source.is_some());

        self.detail_cache.remove(id);
        self.detail_generation += 1;
        self.detail_loading = None;
        if has_source {
            self.rebuild_crop_thumbnail(id);
        } else {
            self.hydrate_missing_thumbnails(cx);
        }
        if let Some(thumbnail) = self.thumbnails.get(&id).cloned() {
            self.detail_placeholder = Some(thumbnail);
        }
        self.request_detail_image(id, cx);
    }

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
        let image_aspect = size.width.0 as f32 / size.height.0 as f32;
        let image_bounds = contained_bounds(viewer_bounds, image_aspect);
        if !image_bounds.contains(&position) {
            return;
        }
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };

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
        let delta = selection_pan_delta(
            turns,
            fraction_x,
            fraction_y,
            pan.effective.w,
            pan.effective.h,
        );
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
            let thumb_source = self.make_thumbnail_source(document_id, page, effective);
            self.crops[index].thumb_source = thumb_source;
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
        let thumb_source = self.make_thumbnail_source(crop.document_id, crop.page, effective);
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
        self.update_selection_pan(event.position, cx);
    }

    pub(super) fn on_zoom_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.zoom_drag_crop {
            self.update_zoom_from_position(id, event.position, cx);
        }
    }

    pub(super) fn begin_tilt_drag(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.tilt_drag_crop = Some(id);
        self.update_tilt_from_position(id, position, cx);
        cx.notify();
    }

    pub(super) fn update_tilt_from_position(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = *self.tilt_slider_bounds.borrow() else {
            return;
        };
        let width = bounds.size.width.as_f32().max(1.0);
        let fraction = ((position.x - bounds.left()).as_f32() / width).clamp(0.0, 1.0);
        let degrees = (-45.0 + fraction * 90.0).round();
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        if (crop.transform.tilt_degrees - degrees).abs() < 0.5 {
            return;
        }
        crop.transform.tilt_degrees = degrees;
        self.rebuild_crop_thumbnail(id);
        cx.notify();
    }

    pub(super) fn finish_tilt_drag(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tilt_drag_crop.take() else {
            return;
        };
        let tilt = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .map(|crop| crop.transform.tilt_degrees)
            .unwrap_or(0.0);
        self.refresh_detail();
        self.status = format!("Selection tilt set to {tilt:+.0} degrees.");
        self.mark_dirty(cx);
    }

    pub(super) fn on_tilt_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tilt_drag_crop {
            self.update_tilt_from_position(id, event.position, cx);
        }
    }

    pub(super) fn reset_crop_transform(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        crop.transform.quarter_turns = 0;
        crop.transform.tilt_degrees = 0.0;
        self.rebuild_crop_thumbnail(id);
        self.refresh_detail();
        self.status = "Reset the selection transformations.".into();
        self.mark_dirty(cx);
    }

    pub(super) fn rebuild_crop_thumbnail(&mut self, id: u64) {
        let Some((source, transform)) =
            self.crops
                .iter()
                .find(|crop| crop.id == id)
                .and_then(|crop| {
                    crop.thumb_source
                        .as_ref()
                        .map(|source| (source.clone(), crop.render_transform()))
                })
        else {
            self.thumbnails.remove(&id);
            return;
        };

        let transformed = apply_transform_with_focus(
            (*source.image).clone(),
            transform,
            source.selection_width,
            source.selection_height,
        );
        self.thumbnails.insert(id, render_image(transformed));
    }

    pub(super) fn rebuild_buffer_thumbnails(&mut self, buffer_index: usize) {
        let items = self
            .crops
            .iter()
            .filter(|crop| crop.buffer == buffer_index)
            .filter_map(|crop| {
                crop.thumb_source
                    .as_ref()
                    .map(|source| (crop.id, crop.render_transform(), source.clone()))
            })
            .collect::<Vec<_>>();

        for (id, transform, source) in items {
            let transformed = apply_transform_with_focus(
                (*source.image).clone(),
                transform,
                source.selection_width,
                source.selection_height,
            );
            self.thumbnails.insert(id, render_image(transformed));
        }
    }
}
