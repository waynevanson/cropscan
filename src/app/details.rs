use super::*;

impl CropScanApp {
    // ---------------------------------------------------------------------
    // Selection page rendering
    // ---------------------------------------------------------------------

    /// Returns the image the selection page should show: the full-resolution
    /// render when it is ready, or whatever was last on screen while a new
    /// selection renders. Slider drags still use the low-resolution thumbnail.
    pub(super) fn detail_render(&self, id: u64) -> Option<Arc<RenderImage>> {
        let cached = self
            .detail_cache
            .get(id)
            .map(|detail| detail.render.clone());
        let dragging = self.tilt_drag_crop == Some(id)
            || self.zoom_drag_crop == Some(id)
            || self.selection_pan.is_some_and(|pan| pan.crop_id == id)
            || self
                .selection_resize
                .is_some_and(|resize| resize.crop_id == id);
        if dragging && let Some(render) = cached.clone() {
            return self.thumbnails.get(&id).cloned().or(Some(render));
        }

        cached.or_else(|| self.detail_placeholder.clone())
    }

    /// Captures the full-resolution image currently visible in the selection
    /// view so it can stay on screen while a different selection renders.
    /// Entering the selection view from the buffer clears the fallback instead
    /// of showing an unrelated selection.
    pub(super) fn remember_visible_detail(&mut self) {
        if let Some(current) = self.open_selection {
            if let Some(render) = self
                .detail_cache
                .get(current)
                .map(|detail| detail.render.clone())
            {
                self.detail_placeholder = Some(render);
            }
        } else {
            self.detail_placeholder = None;
        }
    }

    pub(super) fn ensure_selection_page_preview(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some((document_id, page)) = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .map(|crop| (crop.document_id, crop.page))
        else {
            return;
        };

        if self.current_document_id == Some(document_id)
            && self.current_page == page
            && self.page_preview.is_some()
        {
            self.selection_page_preview = None;
            return;
        }
        if self
            .selection_page_preview
            .as_ref()
            .is_some_and(|preview| preview.document_id == document_id && preview.page == page)
        {
            return;
        }

        let Some(bytes) = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
            .map(|document| document.bytes.clone())
        else {
            return;
        };
        let scale = self.preview_scale;
        self.selection_preview_generation += 1;
        let generation = self.selection_preview_generation;
        self.selection_page_preview = None;

        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move { pdf::render_page(&bytes, page, scale) })
                .await;
            let Ok(bitmap) = rendered else {
                return;
            };
            let Ok(image) = bitmap.to_rgba_image() else {
                return;
            };

            this.update(cx, |this, cx| {
                if this.selection_preview_generation != generation {
                    return;
                }
                let thumb_source = this
                    .crops
                    .iter()
                    .find(|crop| crop.id == id)
                    .and_then(|crop| {
                        thumbnail_source_from_image(
                            &image,
                            crop.effective_rect(),
                            crop.transform.tilt_degrees,
                        )
                    });
                let render = render_image(image.clone());
                this.selection_page_preview = Some(SelectionPagePreview {
                    document_id,
                    page,
                    render,
                    bitmap: image,
                });
                if let Some(crop) = this.crops.iter_mut().find(|crop| crop.id == id) {
                    crop.thumb_source = thumb_source;
                }
                this.rebuild_crop_thumbnail(id);
                if this.open_selection == Some(id)
                    && let Some(thumbnail) = this.thumbnails.get(&id).cloned()
                {
                    this.detail_placeholder = Some(thumbnail);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Renders the open selection straight from the PDF at export resolution so
    /// the selection page matches the exported PNG instead of a 115 DPI preview.
    pub(super) fn request_detail_image(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.detail_cache.contains(id) {
            if let Some(render) = self
                .detail_cache
                .get(id)
                .map(|detail| detail.render.clone())
            {
                self.detail_placeholder = Some(render);
            }
            self.detail_cache.touch(id);
            return;
        }
        if self.detail_loading == Some(id) {
            return;
        }

        self.detail_generation += 1;
        let generation = self.detail_generation;
        self.detail_loading = Some(id);

        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            self.detail_loading = None;
            return;
        };
        let (document_id, page, rect) = (crop.document_id, crop.page, crop.effective_rect());
        let rotation = crop.transform.tilt_degrees;
        let Some(bytes) = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
            .map(|document| document.bytes.clone())
        else {
            self.detail_loading = None;
            return;
        };

        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move {
                    let (bitmap, selection_width, selection_height) =
                        pdf::render_page_selection(&bytes, page, SAVE_SCALE, rect, rotation)?;
                    Ok::<_, anyhow::Error>((
                        bitmap.to_rgba_image()?,
                        selection_width,
                        selection_height,
                    ))
                })
                .await;

            this.update(cx, |this, cx| {
                if this.detail_generation != generation {
                    return;
                }
                this.detail_loading = None;
                match rendered {
                    Ok((base, selection_width, selection_height)) => {
                        this.install_detail_image(id, base, selection_width, selection_height, cx)
                    }
                    Err(err) => {
                        this.status = format!("Could not render the selection: {err:#}");
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn install_detail_image(
        &mut self,
        id: u64,
        base: RgbaImage,
        selection_width: u32,
        selection_height: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        let transform = crop.render_transform();
        let base = Arc::new(base);
        let render = render_image(apply_transform_with_focus(
            (*base).clone(),
            transform,
            selection_width,
            selection_height,
        ));
        self.detail_cache.insert(DetailImage {
            crop_id: id,
            base,
            selection_width,
            selection_height,
            render,
        });
        if self.open_selection == Some(id) {
            self.detail_placeholder = self
                .detail_cache
                .get(id)
                .map(|detail| detail.render.clone());
        }
        cx.notify();
    }

    /// Rebuilds the selection page render from the full-resolution crop. Slider
    /// drags use the thumbnail instead, so only update this once a drag ends.
    pub(super) fn refresh_detail(&mut self) {
        let Some(id) = self.open_selection else {
            return;
        };
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };
        let transform = crop.render_transform();

        // The full-resolution base may still be rendering, in which case
        // `rebuild_crop_thumbnail` has already refreshed the low-resolution
        // fallback the selection page shows in the meantime.
        if let Some(detail) = self.detail_cache.get_mut(id) {
            let render = render_image(apply_transform_with_focus(
                (*detail.base).clone(),
                transform,
                detail.selection_width,
                detail.selection_height,
            ));
            detail.render = render;
        }
        if self.open_selection == Some(id) {
            self.detail_placeholder = self
                .detail_cache
                .get(id)
                .map(|detail| detail.render.clone());
        }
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
