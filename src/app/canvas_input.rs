use super::*;

impl CropScanApp {
    // ---------------------------------------------------------------------
    // Drawing crops
    // ---------------------------------------------------------------------

    pub(super) fn on_page_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.page_preview.is_none() {
            return;
        }

        if self.context_menu.take().is_some() {
            cx.notify();
        }

        if event.click_count > 1
            && let Some(crop_id) = self.crop_at(event.position)
        {
            if self.open_selection == Some(crop_id) {
                self.exit_selection_view();
                self.status = "Showing the full page without rotation.".into();
                cx.notify();
            } else {
                self.focus_selection(crop_id, cx);
            }
            return;
        }

        if let Some(rotate) = self.crop_rotation_handle_at(event.position) {
            let crop_id = rotate.crop_id;
            let Some(image) = self.page_image_bounds() else {
                return;
            };
            let Some(crop) = self.crops.iter().find(|crop| crop.id == crop_id) else {
                return;
            };
            let Some(page_aspect) = self.current_source_aspect() else {
                return;
            };
            let (rect, _) = crop_display_rect(
                crop.effective_rect(),
                crop.transform.tilt_degrees,
                page_aspect,
                self.page_rotation,
            );
            let crop_bounds = norm_to_bounds(image, rect);
            let center = crop_bounds.center();
            self.active_rotate = Some(CropRotate {
                crop_id,
                start_angle: pointer_angle(center, event.position),
                original_degrees: crop.transform.tilt_degrees,
            });
            self.pending_drag = None;
            self.active_resize = None;
            self.active_move = None;
            self.hover_handle = None;
            self.hover_rotate = Some(rotate);
            self.hover_crop = None;
            self.status = "Drag just outside a corner to rotate the selection.".into();
            cx.notify();
            return;
        }

        if let Some((crop_id, handle)) = self.crop_handle_at(event.position) {
            let Some(start) = self.normalised_raw(event.position) else {
                return;
            };
            let Some(original) = self
                .crops
                .iter()
                .find(|crop| crop.id == crop_id)
                .map(|crop| crop.effective_rect())
            else {
                return;
            };

            self.active_resize = Some(CropResize {
                crop_id,
                handle,
                start,
                original,
                current: original,
                out_of_bounds: false,
                rotation: self
                    .crops
                    .iter()
                    .find(|crop| crop.id == crop_id)
                    .map_or(0.0, |crop| crop.transform.tilt_degrees),
            });
            self.pending_drag = None;
            self.active_move = None;
            self.active_rotate = None;
            self.hover_handle = Some((crop_id, handle));
            self.hover_rotate = None;
            self.hover_crop = None;
            self.status = "Drag the handle to resize the selection.".into();
            cx.notify();
            return;
        }

        if let Some(crop_id) = self.crop_at(event.position) {
            let Some(start) = self.normalised_raw(event.position) else {
                return;
            };
            let Some(original) = self
                .crops
                .iter()
                .find(|crop| crop.id == crop_id)
                .map(|crop| crop.effective_rect())
            else {
                return;
            };

            self.active_move = Some(CropMove {
                crop_id,
                start,
                original,
                current: original,
                out_of_bounds: false,
            });
            self.pending_drag = None;
            self.active_resize = None;
            self.active_rotate = None;
            self.hover_handle = None;
            self.hover_rotate = None;
            self.hover_crop = Some(crop_id);
            self.status = "Drag to move the selection.".into();
            cx.notify();
            return;
        }

        let Some(position) = self.normalised_at(event.position, false) else {
            return;
        };

        self.pending_drag = Some(DragSelection {
            start: position,
            current: position,
            out_of_bounds: false,
        });
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.status = "Drag to size the crop, then release over the page background.".into();
        cx.notify();
    }

    pub(super) fn on_page_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.page_preview.is_none() {
            return;
        }

        let crop_id = self.crop_at(event.position);
        self.context_menu = crop_id.map(|crop_id| CanvasContextMenu {
            crop_id,
            position: event.position,
        });
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = crop_id;
        if crop_id.is_some() {
            self.status = "Choose an action for this selection.".into();
        }
        cx.notify();
    }

    pub(super) fn on_page_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut drag) = self.pending_drag {
            let outside = self.pointer_outside_page(event.position);
            let Some(mut position) = self.normalised_at(event.position, true) else {
                return;
            };
            if event.modifiers.shift {
                let (xs, ys) = self.snap_targets(None);
                let (threshold_x, threshold_y) = self.snap_thresholds();
                position = snapped_point(
                    position,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                );
            }
            drag.current = position;
            drag.out_of_bounds = outside;
            self.pending_drag = Some(drag);
            cx.notify();
            return;
        }

        if let Some(active_rotate) = self.active_rotate {
            self.update_crop_rotate(active_rotate, event.position, event.modifiers.shift, cx);
            return;
        }

        if let Some(mut resize) = self.active_resize {
            // Clamp to the page so a resize can be finished by releasing over
            // the surrounding canvas, not just over the printed page itself.
            if let Some(position) = self.normalised_at(event.position, true) {
                let delta = NormPoint {
                    x: position.x - resize.start.x,
                    y: position.y - resize.start.y,
                };
                let (min_width, min_height) = self.minimum_crop_fraction();
                let page_aspect = self.current_source_aspect().unwrap_or(1.0);
                let rect = resized_rotated_rect(
                    resize.original,
                    resize.handle,
                    delta,
                    min_width,
                    min_height,
                    resize.rotation,
                    page_aspect,
                );
                resize.current = if event.modifiers.shift && resize.rotation.abs() < 0.01 {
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
            }
            resize.out_of_bounds = false;
            self.active_resize = Some(resize);
            cx.notify();
            return;
        }

        if let Some(mut moving) = self.active_move {
            let Some(position) = self.normalised_raw(event.position) else {
                return;
            };
            let delta = NormPoint {
                x: position.x - moving.start.x,
                y: position.y - moving.start.y,
            };
            let rect = moved_rect(moving.original, delta);
            moving.current = if event.modifiers.shift {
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
            moving.out_of_bounds = self.pointer_outside_page(event.position);
            self.active_move = Some(moving);
            cx.notify();
            return;
        }

        let hovered_rotate = self.crop_rotation_handle_at(event.position);
        let hovered_handle = if hovered_rotate.is_none() {
            self.crop_handle_at(event.position)
        } else {
            None
        };
        let hovered_crop = if hovered_rotate.is_none() && hovered_handle.is_none() {
            self.crop_at(event.position)
        } else {
            None
        };
        if hovered_rotate != self.hover_rotate
            || hovered_handle != self.hover_handle
            || hovered_crop != self.hover_crop
        {
            self.hover_rotate = hovered_rotate;
            self.hover_handle = hovered_handle;
            self.hover_crop = hovered_crop;
            cx.notify();
        }
    }

    pub(super) fn on_page_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_drag.is_some() {
            self.finish_pending_selection(event.position, event.modifiers.shift, cx);
        } else if self.active_rotate.is_some() {
            self.finish_crop_rotate(false, cx);
        } else if self.active_resize.is_some() {
            self.finish_crop_resize(event.position, event.modifiers.shift, cx);
        } else if self.active_move.is_some() {
            self.finish_crop_move(event.position, event.modifiers.shift, cx);
        }
    }

    pub(super) fn on_page_mouse_up_out(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Releasing over the background around the PDF still completes the
        // crop, clamping the rectangle to the page edge.
        let inside_canvas = self
            .canvas_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&event.position));
        if inside_canvas {
            if self.finish_pending_selection(event.position, event.modifiers.shift, cx) {
                return;
            }
            if self.active_rotate.is_some() {
                self.finish_crop_rotate(false, cx);
                return;
            }
            if self.active_resize.is_some() {
                self.finish_crop_resize(event.position, event.modifiers.shift, cx);
                return;
            }
            if self.active_move.is_some() {
                self.finish_crop_move(event.position, event.modifiers.shift, cx);
                return;
            }
        }

        let cancelled_drag = self.pending_drag.take().is_some();
        let cancelled_resize = self.active_resize.take().is_some();
        let cancelled_move = self.active_move.take().is_some();
        if self.active_rotate.is_some() {
            self.finish_crop_rotate(true, cx);
            return;
        }
        if cancelled_drag || cancelled_resize || cancelled_move {
            self.status = "Selection cancelled: release over the page background to finish.".into();
            cx.notify();
        }
    }

    pub(super) fn finish_pending_selection(
        &mut self,
        position: Point<Pixels>,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut drag) = self.pending_drag.take() else {
            return false;
        };
        let Some(mut position) = self.normalised_at(position, true) else {
            return true;
        };
        if shift {
            let (xs, ys) = self.snap_targets(None);
            let (threshold_x, threshold_y) = self.snap_thresholds();
            position = snapped_point(
                position,
                SnapLines {
                    xs: &xs,
                    ys: &ys,
                    threshold_x,
                    threshold_y,
                },
            );
        }
        drag.current = position;
        self.commit_new_selection(drag, cx);
        true
    }
}
