use super::*;
use image::Rgba;
use imageproc::geometric_transformations::{Border, Interpolation, rotate_about_center_no_crop};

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
        self.page_rotation = 0.0;
        self.rotated_page_preview = None;
    }

    pub(super) fn exit_selection_view(&mut self) {
        self.open_selection = None;
        self.reset_page_view();
    }

    /// The unrotated page aspect. Rotation is applied separately so selection
    /// geometry can be mapped back into page coordinates.
    pub(super) fn current_source_aspect(&self) -> Option<f32> {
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

    /// The page pixels currently shown, including the rotated page image.
    pub(super) fn display_page_render(&self) -> Option<Arc<RenderImage>> {
        if let Some(rotated) = &self.rotated_page_preview {
            return Some(rotated.render.clone());
        }
        self.page_preview
            .as_ref()
            .map(|preview| preview.render.clone())
    }

    pub(super) fn rebuild_rotated_page_preview(&mut self) {
        if self.page_rotation.abs() < 0.01 {
            self.rotated_page_preview = None;
            return;
        }
        let rotated = self.page_preview.as_ref().map(|preview| {
            rotate_about_center_no_crop(
                &preview.bitmap,
                self.page_rotation.to_radians(),
                Interpolation::Bilinear,
                Border::Constant(Rgba([255, 255, 255, 255])),
            )
        });
        self.rotated_page_preview = rotated.map(|image| RotatedPagePreview {
            render: render_image(image),
        });
    }

    /// Re-applies the focused selection's rotation and re-zooms the page to it.
    pub(super) fn refresh_focused_selection_view(&mut self) {
        let Some(id) = self.open_selection else {
            self.page_rotation = 0.0;
            self.rotated_page_preview = None;
            return;
        };
        let Some((rect, tilt_degrees, transform, document_id, page)) =
            self.crops.iter().find(|crop| crop.id == id).map(|crop| {
                (
                    crop.effective_rect(),
                    crop.transform.tilt_degrees,
                    crop.transform,
                    crop.document_id,
                    crop.page,
                )
            })
        else {
            return;
        };
        if self.current_document_id != Some(document_id) || self.current_page != page {
            return;
        }
        let page_aspect = self.page_aspect_for(document_id, page).unwrap_or(1.0);
        let rotation = selection_view_rotation(&transform);
        let bounds = selection_display_bounds(rect, tilt_degrees, page_aspect, rotation);
        self.page_rotation = rotation;
        self.set_page_view(focus_view_for_bounds(bounds));
        self.rebuild_rotated_page_preview();
    }

    /// Size of the unrotated page, in screen pixels, at the current zoom.
    pub(super) fn page_pixel_size(&self) -> Option<(f32, f32)> {
        let image = self.page_image_bounds()?;
        let aspect = self.current_source_aspect()?;
        let (_, display_height) = rotated_page_units(aspect, self.page_rotation);
        let page_height = image.size.height.as_f32() / display_height.max(0.0001);
        Some((aspect * page_height, page_height))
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
