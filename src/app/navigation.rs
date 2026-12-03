use super::*;

impl CropScanApp {
    pub(super) fn current_view_state(&self) -> ViewState {
        ViewState {
            buffer: self.open_buffer,
            selection: self.open_selection,
            document_id: self.current_document_id,
            page: self.current_page,
            page_view: self.page_view,
        }
    }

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

    pub(super) fn push_current_view(&mut self) {
        let view = self.current_view_state();
        if self.view_history.last().copied() != Some(view) {
            self.view_history.push(view);
        }
    }

    pub(super) fn view_state_valid(&self, view: ViewState) -> bool {
        if let Some(index) = view.buffer
            && index >= self.buffers.len()
        {
            return false;
        }
        if let Some(id) = view.selection
            && !self.crops.iter().any(|crop| crop.id == id)
        {
            return false;
        }
        if let Some(document_id) = view.document_id
            && let Some(document) = self
                .documents
                .iter()
                .find(|document| document.id == document_id)
            && view.page >= document.page_sizes.len()
        {
            return false;
        }
        true
    }

    pub(super) fn go_back(&mut self, cx: &mut Context<Self>) {
        let mut restored = None;
        while let Some(view) = self.view_history.pop() {
            if self.view_state_valid(view) {
                restored = Some(view);
                break;
            }
        }

        let previous_page = (self.current_document_id, self.current_page);
        if let Some(view) = restored {
            if let Some(document_id) = view.document_id
                && let Some(document) = self
                    .documents
                    .iter()
                    .find(|document| document.id == document_id)
            {
                self.current_document_id = Some(document_id);
                self.current_page = view.page.min(document.page_sizes.len().saturating_sub(1));
                self.document_pages.insert(document_id, self.current_page);
            }
            self.open_buffer = view.buffer;
            self.open_selection = view.selection;
            self.page_view = view.page_view;
        } else {
            self.open_buffer = None;
            self.open_selection = None;
            self.reset_page_view();
        }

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

        let page_changed = previous_page != (self.current_document_id, self.current_page);
        if self.open_buffer.is_none() && (page_changed || self.page_preview.is_none()) {
            self.render_current_page(cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn open_buffer_page(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.buffers.len() {
            return;
        }
        let target = ViewState {
            buffer: Some(index),
            selection: None,
            ..self.current_view_state()
        };
        if self.current_view_state() != target {
            self.push_current_view();
        }
        self.open_buffer = Some(index);
        self.open_selection = None;
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.status = format!(
            "Showing all {} selection(s) in {}.",
            self.buffer_crop_count(index),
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
        let page_aspect = self.page_aspect_for(document_id, page).unwrap_or(1.0);
        let view = focus_view_for_selection(
            crop.effective_rect(),
            crop.transform.tilt_degrees,
            page_aspect,
        );

        let target = ViewState {
            buffer: None,
            selection: Some(id),
            document_id: Some(document_id),
            page,
            page_view: Some(view),
        };
        if self.current_view_state() != target {
            self.push_current_view();
        }

        self.remember_current_page();
        let changed = self.current_document_id != Some(document_id) || self.current_page != page;
        self.current_document_id = Some(document_id);
        self.current_page = page;
        self.document_pages.insert(document_id, page);
        self.open_buffer = None;
        self.open_selection = Some(id);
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
            cx.notify();
        }
        self.mark_view_change(cx);
    }

    pub(super) fn buffer_crop_count(&self, index: usize) -> usize {
        self.crops
            .iter()
            .filter(|crop| crop.buffer == index)
            .count()
    }
}
