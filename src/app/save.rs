use super::*;

impl CropScanApp {
    pub(super) fn pick_save_dir(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(SharedString::from("Choose an output folder")),
        });

        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| {
                        this.status = format!("Selections will be saved to {}.", path.display());
                        this.save_dir = Some(path);
                        this.mark_dirty(cx);
                    })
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

    pub(super) fn start_save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        let Some(dir) = self.save_dir.clone() else {
            self.status = "Choose an output folder before saving.".into();
            cx.notify();
            return;
        };
        if self.crops.is_empty() {
            self.status = "There are no selections to save.".into();
            cx.notify();
            return;
        }

        let sources = self
            .documents
            .iter()
            .map(|document| (document.id, document.bytes.clone()))
            .collect::<HashMap<_, _>>();
        let jobs = self
            .crops
            .iter()
            .filter_map(|crop| {
                let buffer = self.buffers.get(crop.buffer)?;
                let document = self
                    .documents
                    .iter()
                    .find(|document| document.id == crop.document_id)?;
                Some(SaveJob {
                    crop_id: crop.id,
                    document_id: document.id,
                    document_name: document.name.clone(),
                    page: crop.page,
                    rect: crop.effective_rect(),
                    transform: crop.render_transform(),
                    rotation: crop.transform.tilt_degrees,
                    buffer_name: buffer.name.clone(),
                })
            })
            .collect::<Vec<_>>();

        if jobs.is_empty() {
            self.status = "There are no selections to save.".into();
            cx.notify();
            return;
        }

        self.busy = true;
        self.status = format!("Rendering and saving {} selection(s)...", jobs.len());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { save_crops(&sources, &jobs, &dir) })
                .await;

            this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(report) => {
                        if report.saved == 0 {
                            this.status =
                                format!("Nothing was saved.{}", format_errors(&report.errors));
                        } else if report.errors.is_empty() {
                            this.status = format!(
                                "Saved {} image(s) to {}.",
                                report.saved,
                                this.save_dir
                                    .as_ref()
                                    .map(|path| path.display().to_string())
                                    .unwrap_or_else(|| "the output folder".into())
                            );
                        } else {
                            this.status = format!(
                                "Saved {} image(s); {} failed.{}",
                                report.saved,
                                report.errors.len(),
                                format_errors(&report.errors)
                            );
                        }
                    }
                    Err(err) => {
                        this.status = format!("Save failed: {err:#}");
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

pub(super) fn save_crops(
    sources: &HashMap<u64, Arc<Vec<u8>>>,
    jobs: &[SaveJob],
    dir: &Path,
) -> Result<SaveReport> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("could not create output folder {}", dir.display()))?;

    let mut by_page: BTreeMap<(u64, usize), Vec<&SaveJob>> = BTreeMap::new();
    for job in jobs {
        by_page
            .entry((job.document_id, job.page))
            .or_default()
            .push(job);
    }

    let mut report = SaveReport::default();
    for ((document_id, page), page_jobs) in by_page {
        let Some(bytes) = sources.get(&document_id) else {
            report
                .errors
                .push(format!("document {document_id}: missing PDF data"));
            continue;
        };

        // A single crop is cheaper to render on its own than to rasterise the
        // whole page and throw most of it away. Multiple crops still share one
        // page render, which avoids decoding the page once per crop.
        if let [job] = page_jobs.as_slice() {
            match pdf::render_page_selection(bytes, page, SAVE_SCALE, job.rect, job.rotation)
                .and_then(|(bitmap, selection_width, selection_height)| {
                    Ok((bitmap.to_rgba_image()?, selection_width, selection_height))
                }) {
                Ok((crop, selection_width, selection_height)) => save_crop(
                    crop,
                    selection_width,
                    selection_height,
                    job,
                    page,
                    dir,
                    &mut report,
                ),
                Err(err) => report.errors.push(format!("page {}: {err:#}", page + 1)),
            }
            continue;
        }

        let page_image = match pdf::render_page(bytes, page, SAVE_SCALE) {
            Ok(bitmap) => match bitmap.to_rgba_image() {
                Ok(image) => image,
                Err(err) => {
                    report.errors.push(format!("page {}: {err:#}", page + 1));
                    continue;
                }
            },
            Err(err) => {
                report.errors.push(format!("page {}: {err:#}", page + 1));
                continue;
            }
        };

        let (page_width, page_height) = page_image.dimensions();
        for job in page_jobs {
            let selection = job.rect.pixel_rect(page_width, page_height);
            if selection.width == 0 || selection.height == 0 {
                report.errors.push(format!(
                    "crop {} on page {}: empty crop",
                    job.crop_id,
                    page + 1
                ));
                continue;
            }
            let region = rotated_pixel_region(selection, job.rotation);
            let Some(crop) = crop_region_with_white(&page_image, region) else {
                report.errors.push(format!(
                    "crop {} on page {}: empty crop",
                    job.crop_id,
                    page + 1
                ));
                continue;
            };
            save_crop(
                crop,
                selection.width,
                selection.height,
                job,
                page,
                dir,
                &mut report,
            );
        }
    }

    Ok(report)
}

pub(super) fn save_crop(
    crop: RgbaImage,
    selection_width: u32,
    selection_height: u32,
    job: &SaveJob,
    page: usize,
    dir: &Path,
    report: &mut SaveReport,
) {
    let output = apply_transform_with_focus(crop, job.transform, selection_width, selection_height);
    let document_slug = slugify(&job.document_name);
    let document_slug = if document_slug.is_empty() {
        "document".to_string()
    } else {
        document_slug
    };
    let buffer_slug = slugify(&job.buffer_name);
    let buffer_slug = if buffer_slug.is_empty() {
        "buffer".to_string()
    } else {
        buffer_slug
    };
    let filename = format!(
        "{document_slug}-{}_{buffer_slug}_page-{:03}_crop-{:03}.png",
        job.document_id,
        page + 1,
        job.crop_id
    );
    let path = unique_path(dir.join(filename));
    match output.save(&path) {
        Ok(()) => {
            report.saved += 1;
        }
        Err(err) => {
            report.errors.push(format!("{}: {err}", path.display()));
        }
    }
}

pub(super) fn format_errors(errors: &[String]) -> String {
    if errors.is_empty() {
        String::new()
    } else {
        format!(" First error: {}", errors[0])
    }
}

pub(super) fn slugify(name: &str) -> String {
    let mut output = String::new();
    let mut previous_dash = false;
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            output.push(character.to_ascii_lowercase());
            previous_dash = false;
        } else if !previous_dash && !output.is_empty() {
            output.push('-');
            previous_dash = true;
        }
    }
    while output.ends_with('-') {
        output.pop();
    }
    output
}

pub(super) fn unique_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }

    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("crop")
        .to_string();
    let extension = path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("png")
        .to_string();

    for suffix in 2..10_000 {
        let candidate = path.with_file_name(format!("{stem}-{suffix}.{extension}"));
        if !candidate.exists() {
            return candidate;
        }
    }

    path
}
