use super::*;

impl CropScanApp {
    pub(super) fn normalize_view(&mut self) {
        if self
            .open_selection
            .is_some_and(|id| !self.crops.iter().any(|crop| crop.id == id))
        {
            self.open_selection = None;
            self.reset_page_view();
        }
        if self
            .open_buffer
            .is_some_and(|index| index >= self.buffers.len())
        {
            self.open_buffer = None;
            self.open_selection = None;
        }
    }

    pub(super) fn open_buffer_page(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.buffers.len() {
            return;
        }
        self.open_buffer = Some(index);
        self.open_selection = None;
        self.reset_page_view();
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.status = format!(
            "Showing {} selection(s) for {} in {}.",
            self.buffer_crop_count(index),
            self.active_document()
                .map(|document| document.name.as_str())
                .unwrap_or("this PDF"),
            self.buffers[index].name
        );
        self.mark_view_change(cx);
    }

    /// Focuses a selection by returning to its PDF page and zooming the page
    /// viewer so the selection and a 20% margin around it stay visible.
    pub(super) fn focus_selection(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        let document_id = crop.document_id;
        let page = crop.page;
        let rect = crop.effective_rect();
        let tilt_degrees = crop.transform.tilt_degrees;
        let rotation = selection_view_rotation(&crop.transform);
        let page_aspect = self.page_aspect_for(document_id, page).unwrap_or(1.0);
        let bounds = selection_display_bounds(rect, tilt_degrees, page_aspect, rotation);
        let view = focus_view_for_bounds(bounds);

        self.remember_current_page();
        let changed = self.current_document_id != Some(document_id) || self.current_page != page;
        self.current_document_id = Some(document_id);
        self.current_page = page;
        self.document_pages.insert(document_id, page);
        self.open_buffer = None;
        self.open_selection = Some(id);
        self.page_rotation = rotation;
        self.set_page_view(view);
        self.tilt_drag_crop = None;
        self.tilt_slider_bounds.borrow_mut().take();
        self.zoom_drag_crop = None;
        self.zoom_slider_bounds.borrow_mut().take();
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.status = "Selection focused. Scroll to pan, Ctrl+scroll to zoom.".into();

        if changed || self.page_preview.is_none() {
            self.render_current_page(cx);
        } else {
            self.rebuild_rotated_page_preview();
            cx.notify();
        }
        self.mark_view_change(cx);
    }

    pub(super) fn buffer_crop_count(&self, index: usize) -> usize {
        let Some(document_id) = self.current_document_id else {
            return 0;
        };
        self.crops
            .iter()
            .filter(|crop| crop.buffer == index && crop.document_id == document_id)
            .count()
    }
}
