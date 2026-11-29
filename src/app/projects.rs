use super::*;

impl CropScanApp {
    // ---------------------------------------------------------------------
    // Projects
    // ---------------------------------------------------------------------

    pub fn open_any_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path.is_dir()
            || path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == project::PROJECT_FILE_NAME)
        {
            self.open_project_path(path, cx);
        } else if path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
        {
            self.import_pdf_paths(vec![path], cx);
        } else {
            self.status = format!(
                "{} is not a PDF or a CropScan project folder.",
                path.display()
            );
            cx.notify();
        }
    }

    pub fn pick_save_project_as(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }
        self.pick_save_project_folder(cx);
    }

    pub fn pick_open_project(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from("Open a CropScan project folder")),
        });

        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| this.open_project_path(path, cx))
                        .ok();
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                this.update(cx, |this, cx| {
                    this.status = format!("Could not open the folder picker: {err}");
                    cx.notify();
                })
                .ok();
            }
            Err(_) => {}
        })
        .detach();
    }

    pub(super) fn pick_save_project_folder(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from("Choose a folder for this project")),
        });

        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| this.save_project_to(path, cx))
                        .ok();
                }
            }
            Ok(Ok(None)) => {}
            Ok(Err(err)) => {
                this.update(cx, |this, cx| {
                    this.status = format!("Could not open the folder picker: {err}");
                    cx.notify();
                })
                .ok();
            }
            Err(_) => {}
        })
        .detach();
    }

    pub(super) fn save_project_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let snapshot = self.project_snapshot();
        let copy_pdfs = self.project_dir.as_deref() != Some(dir.as_path());
        let revision = self.revision;
        self.busy = true;
        self.saving_project = true;
        self.status = format!("Saving the project to {}...", dir.display());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let dir_for_save = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { project::save(&dir_for_save, &snapshot, copy_pdfs) })
                .await;

            this.update(cx, |this, cx| {
                this.busy = false;
                this.saving_project = false;
                match result {
                    Ok(()) => {
                        this.project_dir = Some(dir.clone());
                        if let Err(err) = window_state::save_recent_project(&dir) {
                            log::warn!("failed to remember the recent project: {err:#}");
                        }
                        if this.revision == revision {
                            this.dirty = false;
                            this.status = format!(
                                "Saved the project to {}.",
                                this.project_dir
                                    .as_ref()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| "the project folder".into())
                            );
                        } else if let Err(err) = this.persist_project() {
                            this.status = format!("Could not save the project: {err:#}");
                        } else {
                            this.status = format!(
                                "Saved the project to {}.",
                                this.project_dir
                                    .as_ref()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| "the project folder".into())
                            );
                        }
                    }
                    Err(err) => {
                        this.status = format!("Could not save the project: {err:#}");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn open_project_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let dir = if path.is_dir() {
            path
        } else {
            path.parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        };

        self.project_generation += 1;
        let generation = self.project_generation;
        self.busy = true;
        self.status = format!("Opening project {}...", dir.display());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let dir_for_load = dir.clone();
            let result = cx
                .background_executor()
                .spawn(async move { project::load(&dir_for_load) })
                .await;

            this.update(cx, |this, cx| {
                if this.project_generation != generation {
                    return;
                }
                this.busy = false;
                match result {
                    Ok(loaded) => this.install_loaded_project(loaded, cx),
                    Err(err) => {
                        this.status = format!("Could not open the project: {err:#}");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn install_loaded_project(
        &mut self,
        loaded: project::LoadedProject,
        cx: &mut Context<Self>,
    ) {
        let selected_document_id = loaded
            .selected_document_id
            .filter(|id| loaded.documents.iter().any(|document| document.id == *id))
            .or_else(|| loaded.documents.first().map(|document| document.id));

        self.documents = loaded
            .documents
            .into_iter()
            .map(|document| PdfDocument {
                id: document.id,
                name: document.name,
                source_path: document.source_path,
                page_sizes: document.page_sizes,
                bytes: document.bytes,
            })
            .collect();
        self.current_document_id = selected_document_id;
        self.next_document_id = loaded.next_document_id;
        let mut buffer = loaded
            .buffers
            .into_iter()
            .next()
            .unwrap_or_else(|| BufferSection::new(0));
        buffer.name = "Buffer".into();
        self.buffers = vec![buffer];
        self.next_crop_id = loaded.next_selection_id;
        self.crops = loaded
            .selections
            .into_iter()
            .map(|selection| Crop {
                id: selection.id,
                document_id: selection.document_id,
                page: selection.page,
                rect: selection.rect,
                buffer: 0,
                transform: selection.transform.unwrap_or_default(),
                thumb_source: None,
            })
            .collect();
        self.thumbnails.clear();
        self.detail_cache.clear();
        self.detail_placeholder = None;
        self.detail_loading = None;
        self.detail_generation += 1;

        self.current_page = self
            .active_page_count()
            .map(|page_count| loaded.current_page.min(page_count - 1))
            .unwrap_or(0);
        self.document_pages.clear();
        if let Some(document_id) = self.current_document_id {
            self.document_pages.insert(document_id, self.current_page);
        }
        self.project_dir = Some(loaded.dir.clone());
        if let Err(err) = window_state::save_recent_project(&loaded.dir) {
            log::warn!("failed to remember the recent project: {err:#}");
        }
        self.dirty = false;
        self.page_generation += 1;
        self.page_preview = None;
        self.page_error = None;
        self.page_loading = false;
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
        self.save_dir = loaded.output_dir.or_else(default_output_dir);

        let project_name = loaded
            .dir
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("project")
            .to_string();
        self.status = if self.documents.is_empty() {
            format!("Opened project {project_name}. Import a scanned PDF to begin.")
        } else {
            format!(
                "Opened project {project_name} with {} PDF(s) and {} selection(s).",
                self.documents.len(),
                self.crops.len()
            )
        };

        if self.active_document().is_some() {
            self.render_current_page(cx);
        }
        self.hydrate_missing_thumbnails(cx);
        self.reset_undo_history();
        cx.notify();
    }

    pub(super) fn project_snapshot(&self) -> ProjectSnapshot {
        ProjectSnapshot {
            documents: self
                .documents
                .iter()
                .map(|document| ProjectDocumentSnapshot {
                    id: document.id,
                    name: document.name.clone(),
                    source_path: document.source_path.clone(),
                    bytes: document.bytes.clone(),
                    page_sizes: document.page_sizes.clone(),
                })
                .collect(),
            buffers: self.buffers.clone(),
            selections: self
                .crops
                .iter()
                .map(|crop| ProjectSelection {
                    id: crop.id,
                    document_id: crop.document_id,
                    page: crop.page,
                    rect: crop.rect,
                    buffer: crop.buffer,
                    transform: Some(crop.transform),
                })
                .collect(),
            next_selection_id: self.next_crop_id,
            next_document_id: self.next_document_id,
            selected_document_id: self.current_document_id,
            selected_buffer: 0,
            current_page: self.current_page,
            output_dir: self.save_dir.clone(),
        }
    }

    pub(super) fn persist_project(&mut self) -> Result<()> {
        let Some(dir) = self.project_dir.clone() else {
            bail!("choose a project folder first");
        };
        let snapshot = self.project_snapshot();
        project::save(&dir, &snapshot, false)?;
        self.dirty = false;
        Ok(())
    }

    pub(super) fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.record_undo_snapshot();
        self.persist_changes(cx);
    }

    pub(super) fn mark_view_change(&mut self, cx: &mut Context<Self>) {
        self.sync_undo_history_view();
        self.persist_changes(cx);
    }

    pub(super) fn persist_changes(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        if !self.saving_project
            && self.project_dir.is_some()
            && let Err(err) = self.persist_project()
        {
            self.status = format!("Could not auto-save the project: {err:#}");
            log::warn!("failed to auto-save project: {err:#}");
        }
        cx.notify();
    }

    pub(super) fn window_title(&self) -> String {
        let name = self
            .project_dir
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("Unsaved project");
        if self.dirty {
            format!("CropScan - {name} (unsaved)")
        } else {
            format!("CropScan - {name}")
        }
    }
}
