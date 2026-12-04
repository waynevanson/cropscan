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
        if self.open_selection == Some(id) {
            self.refresh_focused_selection_view();
        }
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
        let rotation = self.crops[index].transform.tilt_degrees;
        let thumb_source = self.make_thumbnail_source(document_id, page, effective, rotation);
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

        if has_source {
            self.rebuild_crop_thumbnail(id);
        } else {
            self.hydrate_missing_thumbnails(cx);
        }
    }
}

impl CropScanApp {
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
        let degrees = normalise_degrees(-179.9 + fraction * 359.8);
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        if (crop.transform.tilt_degrees - degrees).abs() < 0.1 {
            return;
        }
        self.set_crop_rotation(id, degrees, cx);
        // Keep the focused view in sync while the slider is being dragged, so
        // the page turns under the selection instead of snapping at release.
        if self.open_selection == Some(id) {
            self.refresh_focused_selection_view();
            cx.notify();
        }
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
        self.finish_zone_edit(id, cx);
        if self.open_selection == Some(id) {
            self.refresh_focused_selection_view();
        }
        self.status = format!("Selection rotated to {tilt:+.0} degrees.");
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
        self.finish_zone_edit(id, cx);
        if self.open_selection == Some(id) {
            self.refresh_focused_selection_view();
        }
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
