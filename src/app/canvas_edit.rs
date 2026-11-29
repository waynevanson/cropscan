use super::*;

impl CropScanApp {
    pub(super) fn commit_new_selection(&mut self, drag: DragSelection, cx: &mut Context<Self>) {
        let Some(document_id) = self.current_document_id else {
            return;
        };
        let rect = NormRect::from_points(drag.start, drag.current);
        let Some(preview) = self.page_preview.as_ref() else {
            return;
        };

        if rect.is_too_small(preview.bitmap.width(), preview.bitmap.height()) {
            self.status = "That crop is too small. Drag a larger rectangle.".into();
            cx.notify();
            return;
        }

        let Some(thumb_source) = self.make_thumbnail_source(document_id, self.current_page, rect)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        let id = self.next_crop_id;
        self.next_crop_id += 1;
        let buffer = 0;
        let buffer_name = self
            .buffers
            .first()
            .map(|buffer| buffer.name.clone())
            .unwrap_or_else(|| "Buffer".into());

        self.crops.push(Crop {
            id,
            document_id,
            page: self.current_page,
            rect,
            buffer,
            transform: Transform::default(),
            thumb_source: Some(thumb_source.clone()),
        });

        let thumbnail = apply_transform_with_focus(
            (*thumb_source.image).clone(),
            Transform::default(),
            thumb_source.selection_width,
            thumb_source.selection_height,
        );
        self.thumbnails.insert(id, render_image(thumbnail));

        self.status = format!(
            "Added a selection on page {} to {buffer_name}.",
            self.current_page + 1
        );
        self.mark_dirty(cx);
    }

    pub(super) fn finish_crop_resize(
        &mut self,
        position: Point<Pixels>,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut resize) = self.active_resize.take() else {
            return;
        };
        // Releasing over the canvas around the page finishes the resize with
        // the rectangle clamped to the page. Only leaving the canvas cancels.
        let inside_canvas = self
            .canvas_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&position));
        if !inside_canvas {
            self.status = "Resize cancelled: the selection returned to its previous area.".into();
            cx.notify();
            return;
        }
        if let Some(position) = self.normalised_at(position, true) {
            let delta = NormPoint {
                x: position.x - resize.start.x,
                y: position.y - resize.start.y,
            };
            let (min_width, min_height) = self.minimum_crop_fraction();
            let rect = resized_rect(resize.original, resize.handle, delta, min_width, min_height);
            resize.current = if shift {
                let (xs, ys) = self.snap_targets(Some(resize.crop_id));
                let (threshold_x, threshold_y) = self.snap_thresholds();
                snapped_resized_rect(
                    rect,
                    resize.handle,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                    min_width,
                    min_height,
                )
            } else {
                rect
            };
            resize.out_of_bounds = false;
        }
        self.commit_crop_resize(resize, cx);
    }

    pub(super) fn commit_crop_resize(&mut self, resize: CropResize, cx: &mut Context<Self>) {
        let Some(index) = self.crops.iter().position(|crop| crop.id == resize.crop_id) else {
            return;
        };
        let page = self.crops[index].page;
        let Some((width, height)) = self
            .page_preview
            .as_ref()
            .map(|preview| preview.bitmap.dimensions())
        else {
            return;
        };

        if resize.current.is_too_small(width, height) {
            self.status = "The crop would be too small. Resize it a little larger.".into();
            cx.notify();
            return;
        }

        let (document_id, page_number) = (self.crops[index].document_id, self.crops[index].page);
        let Some(thumb_source) =
            self.make_thumbnail_source(document_id, page_number, resize.current)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        self.crops[index].rect = resize.current;
        self.crops[index].transform.zoom = 1.0;
        self.crops[index].thumb_source = Some(thumb_source);
        self.detail_cache.remove(resize.crop_id);
        self.detail_generation += 1;
        self.detail_loading = None;
        self.rebuild_crop_thumbnail(resize.crop_id);
        self.status = format!("Resized the selection on page {}.", page + 1);
        self.mark_dirty(cx);
    }

    pub(super) fn finish_crop_move(
        &mut self,
        position: Point<Pixels>,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut moving) = self.active_move.take() else {
            return;
        };
        if let Some(position) = self.normalised_raw(position) {
            let delta = NormPoint {
                x: position.x - moving.start.x,
                y: position.y - moving.start.y,
            };
            let rect = moved_rect(moving.original, delta);
            moving.current = if shift {
                let (xs, ys) = self.snap_targets(Some(moving.crop_id));
                let (threshold_x, threshold_y) = self.snap_thresholds();
                snapped_moved_rect(
                    rect,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                )
            } else {
                rect
            };
        }
        self.commit_crop_move(moving, cx);
    }

    pub(super) fn commit_crop_move(&mut self, moving: CropMove, cx: &mut Context<Self>) {
        let Some(index) = self.crops.iter().position(|crop| crop.id == moving.crop_id) else {
            return;
        };
        let page = self.crops[index].page;

        let (document_id, page_number) = (self.crops[index].document_id, self.crops[index].page);
        let Some(thumb_source) =
            self.make_thumbnail_source(document_id, page_number, moving.current)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        self.crops[index].rect = moving.current;
        self.crops[index].transform.zoom = 1.0;
        self.crops[index].thumb_source = Some(thumb_source);
        self.detail_cache.remove(moving.crop_id);
        self.detail_generation += 1;
        self.detail_loading = None;
        self.rebuild_crop_thumbnail(moving.crop_id);
        self.status = format!("Moved the selection on page {}.", page + 1);
        self.mark_dirty(cx);
    }
}
