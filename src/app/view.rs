use super::*;

impl CropScanApp {
    /// The page region the PDF viewer currently shows. `None` means "fit the
    /// whole page", which keeps the existing padded layout.
    pub(super) fn page_view_rect(&self) -> NormRect {
        self.page_view.unwrap_or(NormRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        })
    }

    pub(super) fn set_page_view(&mut self, view: NormRect) {
        let view = clamp_page_view(view);
        self.page_view = if view.w >= 0.999 && view.h >= 0.999 {
            None
        } else {
            Some(view)
        };
    }

    pub(super) fn reset_page_view(&mut self) {
        self.page_view = None;
    }

    pub(super) fn page_image_bounds(&self) -> Option<Bounds<Pixels>> {
        let canvas = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        Some(page_view_bounds(canvas, aspect, self.page_view_rect()))
    }

    /// How much the current view is magnified compared with a full-page fit.
    pub(super) fn page_display_zoom(&self) -> f32 {
        if self.page_view.is_none() {
            return 1.0;
        }
        let Some(canvas) = *self.canvas_bounds.borrow() else {
            return 1.0;
        };
        let Some(aspect) = self.current_page_aspect() else {
            return 1.0;
        };
        let full = fit_bounds(canvas, aspect);
        let current = page_view_bounds(canvas, aspect, self.page_view_rect());
        (current.size.height.as_f32() / full.size.height.as_f32().max(1.0)).max(1.0)
    }

    /// Zooms the PDF viewer around an anchor point in page coordinates. When no
    /// anchor is supplied, the centre of the current view stays put.
    pub(super) fn zoom_page_by(&mut self, scale: f32, anchor: Option<NormPoint>) {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let view = self.page_view_rect();
        let anchor = anchor.unwrap_or(NormPoint {
            x: view.x + view.w / 2.0,
            y: view.y + view.h / 2.0,
        });
        let anchor_x = ((anchor.x - view.x) / view.w).clamp(0.0, 1.0);
        let anchor_y = ((anchor.y - view.y) / view.h).clamp(0.0, 1.0);
        let width = (view.w / scale).clamp(MIN_PAGE_VIEW_SIZE, 1.0);
        let height = (view.h / scale).clamp(MIN_PAGE_VIEW_SIZE, 1.0);
        self.set_page_view(NormRect {
            x: anchor.x - anchor_x * width,
            y: anchor.y - anchor_y * height,
            w: width,
            h: height,
        });
    }

    pub(super) fn zoom_page_in(&mut self) {
        self.zoom_page_by(PAGE_ZOOM_STEP, None);
    }

    pub(super) fn zoom_page_out(&mut self) {
        self.zoom_page_by(1.0 / PAGE_ZOOM_STEP, None);
    }

    pub(super) fn on_page_scroll(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let delta = event.delta.pixel_delta(px(20.0));
        if delta.x.as_f32().abs() < 0.01 && delta.y.as_f32().abs() < 0.01 {
            return;
        }

        if event.modifiers.control || event.modifiers.platform {
            let anchor = self.normalised_at(event.position, true);
            let scale = if delta.y.as_f32() > 0.0 {
                PAGE_ZOOM_STEP
            } else {
                1.0 / PAGE_ZOOM_STEP
            };
            self.zoom_page_by(scale, anchor);
            cx.notify();
            return;
        }

        if self.page_view.is_none() {
            return;
        }
        let Some(image) = self.page_image_bounds() else {
            return;
        };
        let width = image.size.width.as_f32().max(1.0);
        let height = image.size.height.as_f32().max(1.0);
        let view = self.page_view_rect();
        self.set_page_view(NormRect {
            x: view.x - delta.x.as_f32() / width * view.w,
            y: view.y - delta.y.as_f32() / height * view.h,
            w: view.w,
            h: view.h,
        });
        cx.notify();
    }

    pub(super) fn on_page_pinch(
        &mut self,
        event: &PinchEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let anchor = self.normalised_at(event.position, true);
        self.zoom_page_by(1.0 + event.delta, anchor);
        cx.notify();
    }
}
