use super::*;

impl CropScanApp {
    pub(super) fn active_document(&self) -> Option<&PdfDocument> {
        let id = self.current_document_id?;
        self.documents.iter().find(|document| document.id == id)
    }

    pub(super) fn active_page_count(&self) -> Option<usize> {
        self.active_document()
            .map(|document| document.page_sizes.len())
    }

    pub(super) fn render_current_page(&mut self, cx: &mut Context<Self>) {
        let Some((document_id, page_count, bytes)) = self.active_document().map(|document| {
            (
                document.id,
                document.page_sizes.len(),
                document.bytes.clone(),
            )
        }) else {
            self.page_generation += 1;
            self.page_loading = false;
            self.page_error = None;
            self.page_preview = None;
            self.rotated_page_preview = None;
            self.pending_drag = None;
            self.active_resize = None;
            self.active_move = None;
            self.active_rotate = None;
            self.hover_handle = None;
            self.hover_rotate = None;
            self.hover_crop = None;
            self.context_menu = None;
            cx.notify();
            return;
        };

        if self.current_page >= page_count {
            self.current_page = 0;
        }
        self.document_pages.insert(document_id, self.current_page);

        let page = self.current_page;
        let scale = self.preview_scale;

        self.page_generation += 1;
        let generation = self.page_generation;
        self.page_loading = true;
        self.page_error = None;
        self.page_preview = None;
        self.rotated_page_preview = None;
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.active_rotate = None;
        self.hover_handle = None;
        self.hover_rotate = None;
        self.hover_crop = None;
        self.context_menu = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move { pdf::render_page(&bytes, page, scale) })
                .await;

            this.update(cx, |this, cx| {
                if this.page_generation != generation {
                    return;
                }

                this.page_loading = false;
                match rendered
                    .and_then(|bitmap| this.install_page_preview(document_id, page, bitmap))
                {
                    Ok(()) => {}
                    Err(err) => {
                        this.page_error = Some(format!("{err:#}"));
                        this.status = format!("Could not render page {}: {err:#}", page + 1);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn install_page_preview(
        &mut self,
        document_id: u64,
        page: usize,
        bitmap: PageBitmap,
    ) -> Result<()> {
        let image = bitmap.to_rgba_image()?;
        self.install_page_thumb_sources(document_id, page, &image);
        let render = render_image(image.clone());
        self.page_preview = Some(PagePreview {
            render,
            bitmap: image,
        });
        self.rebuild_rotated_page_preview();
        Ok(())
    }

    /// Fills in the low-resolution crop sources used by the buffer grid.
    pub(super) fn install_page_thumb_sources(
        &mut self,
        document_id: u64,
        page: usize,
        image: &RgbaImage,
    ) {
        let mut changed_buffers = Vec::new();
        for crop in &mut self.crops {
            if crop.document_id == document_id
                && crop.page == page
                && crop.thumb_source.is_none()
                && let Some(source) = thumbnail_source_from_image(
                    image,
                    crop.effective_rect(),
                    crop.transform.tilt_degrees,
                )
            {
                crop.thumb_source = Some(source);
                changed_buffers.push(crop.buffer);
            }
        }

        changed_buffers.sort_unstable();
        changed_buffers.dedup();
        for buffer in changed_buffers {
            self.rebuild_buffer_thumbnails(buffer);
        }
    }

    pub(super) fn page_needs_thumbnails(&self, document_id: u64, page: usize) -> bool {
        self.crops.iter().any(|crop| {
            crop.document_id == document_id && crop.page == page && crop.thumb_source.is_none()
        })
    }

    pub(super) fn hydrate_missing_thumbnails(&mut self, cx: &mut Context<Self>) {
        let mut pages: BTreeMap<(u64, usize), Arc<Vec<u8>>> = BTreeMap::new();
        for crop in &self.crops {
            if crop.thumb_source.is_some() {
                continue;
            }
            // The current page preview is already being rendered and will fill
            // in these thumbnails when it arrives.
            if self.page_loading
                && self.current_document_id == Some(crop.document_id)
                && self.current_page == crop.page
            {
                continue;
            }
            if let Some(document) = self
                .documents
                .iter()
                .find(|document| document.id == crop.document_id)
            {
                pages
                    .entry((document.id, crop.page))
                    .or_insert_with(|| document.bytes.clone());
            }
        }
        if pages.is_empty() {
            return;
        }

        let generation = self.project_generation;
        let scale = self.preview_scale;
        let requests = pages
            .into_iter()
            .map(|((document_id, page), bytes)| (document_id, page, bytes))
            .collect::<Vec<_>>();

        cx.spawn(async move |this, cx| {
            for (document_id, page, bytes) in requests {
                let needed = this
                    .update(cx, |this, _| {
                        this.project_generation == generation
                            && this.page_needs_thumbnails(document_id, page)
                    })
                    .unwrap_or(false);
                if !needed {
                    continue;
                }

                let rendered = cx
                    .background_executor()
                    .spawn(async move { pdf::render_page(&bytes, page, scale) })
                    .await;
                let Ok(bitmap) = rendered else {
                    continue;
                };
                let Ok(image) = bitmap.to_rgba_image() else {
                    continue;
                };

                this.update(cx, |this, cx| {
                    if this.project_generation != generation {
                        return;
                    }
                    this.install_page_thumb_sources(document_id, page, &image);
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    /// Keeps the preview render in step with the display scale factor so moving
    /// the window to a HiDPI screen re-renders the page at device resolution.
    pub(super) fn sync_preview_scale(&mut self, window: &Window, cx: &mut Context<Self>) {
        let scale = preview_scale_for(window);
        if (self.preview_scale - scale).abs() < 0.01 {
            return;
        }
        self.preview_scale = scale;
        if self.active_document().is_some() {
            self.render_current_page(cx);
        }
    }
}
