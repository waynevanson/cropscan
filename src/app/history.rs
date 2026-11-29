use super::*;

impl CropScanApp {
    pub(super) fn reset_undo_history(&mut self) {
        self.undo_history.clear();
        self.redo_history.clear();
        self.undo_history.push(self.project_snapshot());
    }

    pub(super) fn can_undo(&self) -> bool {
        self.undo_history.len() > 1
    }

    pub(super) fn can_redo(&self) -> bool {
        !self.redo_history.is_empty()
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.undo_history.len() <= 1 {
            self.status = "Nothing to undo.".into();
            cx.notify();
            return;
        }

        let current = self.undo_history.pop().expect("history is not empty");
        push_bounded(&mut self.redo_history, current);

        let snapshot = self
            .undo_history
            .last()
            .cloned()
            .expect("history has a previous state");
        self.apply_history_snapshot(snapshot, cx);
        self.status = "Undid the last change.".into();
        self.persist_changes(cx);
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(snapshot) = self.redo_history.pop() else {
            self.status = "Nothing to redo.".into();
            cx.notify();
            return;
        };

        push_bounded(&mut self.undo_history, snapshot.clone());
        self.apply_history_snapshot(snapshot, cx);
        self.status = "Redid the last change.".into();
        self.persist_changes(cx);
    }

    pub(super) fn record_undo_snapshot(&mut self) {
        let snapshot = self.project_snapshot();
        if self
            .undo_history
            .last()
            .is_some_and(|last| snapshots_equivalent(last, &snapshot))
        {
            return;
        }

        push_bounded(&mut self.undo_history, snapshot);
        self.redo_history.clear();
    }

    /// View-only changes do not create history entries, but keeping the latest
    /// snapshot's view fields current stops undo from jumping to an old page.
    pub(super) fn sync_undo_history_view(&mut self) {
        if let Some(last) = self.undo_history.last_mut() {
            last.selected_document_id = self.current_document_id;
            last.current_page = self.current_page;
        }
    }

    fn apply_history_snapshot(&mut self, snapshot: ProjectSnapshot, cx: &mut Context<Self>) {
        let ProjectSnapshot {
            documents,
            buffers,
            selections,
            next_selection_id,
            next_document_id,
            selected_document_id,
            current_page,
            output_dir,
            ..
        } = snapshot;

        self.documents = documents
            .into_iter()
            .map(|document| PdfDocument {
                id: document.id,
                name: document.name,
                source_path: document.source_path,
                page_sizes: document.page_sizes,
                bytes: document.bytes,
            })
            .collect();
        self.buffers = buffers;
        self.crops = selections
            .into_iter()
            .map(|selection| Crop {
                id: selection.id,
                document_id: selection.document_id,
                page: selection.page,
                rect: selection.rect,
                buffer: selection.buffer,
                transform: selection.transform.unwrap_or_default(),
                thumb_source: None,
            })
            .collect();
        self.next_crop_id = next_selection_id;
        self.next_document_id = next_document_id;
        self.save_dir = output_dir;
        self.current_document_id = selected_document_id
            .filter(|id| self.documents.iter().any(|document| document.id == *id))
            .or_else(|| self.documents.first().map(|document| document.id));
        self.current_page = self
            .active_page_count()
            .map(|page_count| current_page.min(page_count.saturating_sub(1)))
            .unwrap_or(0);
        self.document_pages.clear();
        if let Some(document_id) = self.current_document_id {
            self.document_pages.insert(document_id, self.current_page);
        }

        self.thumbnails.clear();
        self.detail_cache.clear();
        self.detail_placeholder = None;
        self.detail_loading = None;
        self.detail_generation += 1;
        self.page_generation += 1;
        self.page_preview = None;
        self.page_loading = false;
        self.page_error = None;
        self.selection_page_preview = None;
        self.selection_preview_generation += 1;

        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.tilt_drag_crop = None;
        self.tilt_slider_bounds.borrow_mut().take();
        self.zoom_drag_crop = None;
        self.zoom_slider_bounds.borrow_mut().take();
        self.selection_pan = None;
        self.selection_resize = None;
        self.selection_handle_hover = None;
        self.open_selection = None;
        self.open_buffer = None;
        self.view_history.clear();

        if self.active_document().is_some() {
            self.render_current_page(cx);
        }
        self.hydrate_missing_thumbnails(cx);
    }
}

fn push_bounded(history: &mut Vec<ProjectSnapshot>, snapshot: ProjectSnapshot) {
    history.push(snapshot);
    if history.len() > MAX_UNDO_HISTORY {
        history.remove(0);
    }
}

fn snapshots_equivalent(a: &ProjectSnapshot, b: &ProjectSnapshot) -> bool {
    a.next_selection_id == b.next_selection_id
        && a.next_document_id == b.next_document_id
        && a.output_dir == b.output_dir
        && a.buffers == b.buffers
        && a.selections == b.selections
        && a.documents.len() == b.documents.len()
        && a.documents.iter().zip(&b.documents).all(|(a, b)| {
            a.id == b.id
                && a.name == b.name
                && a.source_path == b.source_path
                && a.page_sizes == b.page_sizes
                && Arc::ptr_eq(&a.bytes, &b.bytes)
        })
}
