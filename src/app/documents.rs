use super::*;

impl CropScanApp {
    // ---------------------------------------------------------------------
    // Documents and pages
    // ---------------------------------------------------------------------

    pub fn pick_pdfs(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(SharedString::from("Import one or more scanned PDFs")),
        });

        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                this.update(cx, |this, cx| this.import_pdf_paths(paths, cx))
                    .ok();
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                this.update(cx, |this, cx| {
                    this.status = format!("Could not open the file picker: {err}");
                    cx.notify();
                })
                .ok();
            }
            Err(_) => {}
        })
        .detach();
    }

    pub(super) fn import_pdf_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }
        if paths.is_empty() {
            return;
        }

        let mut imported_names = Vec::new();
        let mut errors = Vec::new();
        let mut last_imported = None;

        for path in paths {
            let canonical = path.canonicalize().unwrap_or_else(|_| path.clone());
            let already_imported = self.documents.iter().any(|document| {
                document
                    .source_path
                    .as_ref()
                    .map(|source| source.canonicalize().unwrap_or_else(|_| source.clone()))
                    .is_some_and(|source| source == canonical)
            });
            if already_imported {
                errors.push(format!("{} is already imported", path.display()));
                continue;
            }

            let bytes = match std::fs::read(&path) {
                Ok(bytes) => Arc::new(bytes),
                Err(err) => {
                    errors.push(format!("could not read {}: {err}", path.display()));
                    continue;
                }
            };

            let page_sizes = match pdf::inspect(&bytes) {
                Ok(page_sizes) => page_sizes,
                Err(err) => {
                    errors.push(format!("could not open {}: {err:#}", path.display()));
                    continue;
                }
            };

            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Document.pdf")
                .to_string();
            let id = self.next_document_id;
            self.next_document_id += 1;
            self.documents.push(PdfDocument {
                id,
                name: name.clone(),
                source_path: Some(path),
                page_sizes,
                bytes,
            });
            imported_names.push(name);
            last_imported = Some(id);
        }

        if let Some(document_id) = last_imported {
            self.remember_current_page();
            self.current_document_id = Some(document_id);
            self.current_page = 0;
            self.document_pages.insert(document_id, 0);
            self.open_selection = None;
            self.open_buffer = None;
            self.reset_page_view();
            self.view_history.clear();
            self.render_current_page(cx);
        }

        if imported_names.is_empty() {
            self.status = if errors.is_empty() {
                "No PDFs were imported.".into()
            } else {
                format!("Could not import any PDFs.{}", format_errors(&errors))
            };
            cx.notify();
            return;
        }

        if errors.is_empty() {
            self.status = if imported_names.len() == 1 {
                format!("Imported {}.", imported_names[0])
            } else {
                format!("Imported {} PDFs.", imported_names.len())
            };
        } else {
            self.status = format!(
                "Imported {} PDF(s); {} failed.{}",
                imported_names.len(),
                errors.len(),
                format_errors(&errors)
            );
        }
        self.mark_dirty(cx);
    }

    pub(super) fn remove_document(&mut self, document_id: u64, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let Some(index) = self
            .documents
            .iter()
            .position(|document| document.id == document_id)
        else {
            return;
        };
        let was_current = self.current_document_id == Some(document_id);
        let removed_name = self.documents.remove(index).name;
        self.document_pages.remove(&document_id);
        let removed_crops = self
            .crops
            .iter()
            .filter(|crop| crop.document_id == document_id)
            .map(|crop| crop.id)
            .collect::<Vec<_>>();
        self.crops.retain(|crop| crop.document_id != document_id);
        self.thumbnails
            .retain(|crop_id, _| !removed_crops.contains(crop_id));

        if was_current {
            self.current_document_id = self
                .documents
                .get(index.min(self.documents.len().saturating_sub(1)))
                .map(|document| document.id);
            self.current_page = self
                .current_document_id
                .and_then(|id| self.document_pages.get(&id).copied())
                .unwrap_or(0);
            if self.current_document_id.is_some() {
                self.render_current_page(cx);
            } else {
                self.page_generation += 1;
                self.page_loading = false;
                self.page_error = None;
                self.page_preview = None;
                self.pending_drag = None;
                self.active_resize = None;
                self.active_move = None;
                self.active_rotate = None;
                self.hover_handle = None;
                self.hover_rotate = None;
                self.hover_crop = None;
                self.context_menu = None;
                self.reset_page_view();
            }
        }

        self.status = format!(
            "Removed {removed_name} and its {} selection(s).",
            removed_crops.len()
        );
        self.mark_dirty(cx);
    }

    pub(super) fn select_document(&mut self, document_id: u64, cx: &mut Context<Self>) {
        if self.current_document_id == Some(document_id)
            || !self
                .documents
                .iter()
                .any(|document| document.id == document_id)
        {
            return;
        }

        self.remember_current_page();
        self.current_document_id = Some(document_id);
        self.current_page = self.document_pages.get(&document_id).copied().unwrap_or(0);
        self.open_selection = None;
        self.open_buffer = None;
        self.reset_page_view();
        self.view_history.clear();
        self.render_current_page(cx);
        self.mark_view_change(cx);
    }

    pub(super) fn remember_current_page(&mut self) {
        if let Some(document_id) = self.current_document_id {
            self.document_pages.insert(document_id, self.current_page);
        }
    }

    pub(super) fn document_page(&self, document_id: u64) -> usize {
        if self.current_document_id == Some(document_id) {
            self.current_page
        } else {
            self.document_pages.get(&document_id).copied().unwrap_or(0)
        }
    }

    pub(super) fn go_to_document_page(
        &mut self,
        document_id: u64,
        page: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(page_count) = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
            .map(|document| document.page_sizes.len())
        else {
            return;
        };
        if page_count == 0 {
            return;
        }

        let page = page.min(page_count - 1);
        let changed = self.current_document_id != Some(document_id) || self.current_page != page;
        if !changed && self.page_preview.is_some() {
            return;
        }

        self.remember_current_page();
        if self.current_document_id != Some(document_id) {
            self.current_document_id = Some(document_id);
            self.open_selection = None;
            self.open_buffer = None;
            self.view_history.clear();
        }
        self.current_page = page;
        self.document_pages.insert(document_id, page);
        self.reset_page_view();
        self.render_current_page(cx);
        self.mark_view_change(cx);
    }
}
