use super::*;

impl CropScanApp {
    pub(super) fn reveal_crop_page(
        &mut self,
        document_id: u64,
        page: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
        else {
            return;
        };
        if page >= document.page_sizes.len() {
            return;
        }

        let changed = self.current_document_id != Some(document_id) || self.current_page != page;
        if self.open_selection.is_some() || self.open_buffer.is_some() {
            self.push_current_view();
        }
        self.remember_current_page();
        self.current_document_id = Some(document_id);
        self.current_page = page;
        self.document_pages.insert(document_id, page);
        self.open_selection = None;
        self.open_buffer = None;
        if changed || self.page_preview.is_none() {
            self.render_current_page(cx);
        }
        self.mark_view_change(cx);
    }
    pub(super) fn current_view_state(&self) -> ViewState {
        ViewState {
            buffer: self.open_buffer,
            selection: self.open_selection,
        }
    }

    pub(super) fn normalize_view(&mut self) {
        if self
            .open_selection
            .is_some_and(|id| !self.crops.iter().any(|crop| crop.id == id))
        {
            self.open_selection = None;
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

        let view = restored.unwrap_or(ViewState {
            buffer: None,
            selection: None,
        });
        self.remember_visible_detail();
        self.open_buffer = view.buffer;
        self.open_selection = view.selection;
        self.tilt_drag_crop = None;
        self.tilt_slider_bounds.borrow_mut().take();
        self.zoom_drag_crop = None;
        self.zoom_slider_bounds.borrow_mut().take();
        self.selection_pan = None;
        self.selection_resize = None;
        self.selection_handle_hover = None;
        if let Some(id) = self.open_selection {
            self.ensure_selection_page_preview(id, cx);
            self.request_detail_image(id, cx);
        } else {
            self.selection_page_preview = None;
            self.selection_preview_generation += 1;
        }
        cx.notify();
    }

    pub(super) fn open_buffer_page(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.buffers.len() {
            return;
        }
        let target = ViewState {
            buffer: Some(index),
            selection: None,
        };
        if self.current_view_state() != target {
            self.push_current_view();
        }
        self.open_buffer = Some(index);
        self.open_selection = None;
        self.detail_placeholder = None;
        self.selection_page_preview = None;
        self.selection_preview_generation += 1;
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.hover_handle = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.status = format!(
            "Showing all {} selection(s) in {}.",
            self.buffer_crop_count(index),
            self.buffers[index].name
        );
        self.mark_view_change(cx);
    }

    pub(super) fn close_buffer_page(&mut self, cx: &mut Context<Self>) {
        self.go_back(cx);
    }

    pub(super) fn open_selection_page(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.crops.iter().any(|crop| crop.id == id) {
            return;
        }
        self.remember_visible_detail();
        let target = ViewState {
            buffer: Some(0),
            selection: Some(id),
        };
        if self.current_view_state() != target {
            self.push_current_view();
        }
        self.open_buffer = Some(0);
        self.open_selection = Some(id);
        self.tilt_drag_crop = None;
        self.tilt_slider_bounds.borrow_mut().take();
        self.zoom_drag_crop = None;
        self.zoom_slider_bounds.borrow_mut().take();
        self.selection_pan = None;
        self.selection_resize = None;
        self.selection_handle_hover = None;
        self.status = "Adjust the transformations for this selection.".into();
        self.ensure_selection_page_preview(id, cx);
        self.request_detail_image(id, cx);
        cx.notify();
    }

    pub(super) fn close_selection_page(&mut self, cx: &mut Context<Self>) {
        self.go_back(cx);
    }

    pub(super) fn buffer_crop_count(&self, index: usize) -> usize {
        self.crops
            .iter()
            .filter(|crop| crop.buffer == index)
            .count()
    }
}
