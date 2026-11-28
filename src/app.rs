use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use anyhow::{Context as _, Result};
use gpui::{
    AnyElement, BorderStyle, Bounds, Context, Corners, CursorStyle, Div, FontWeight, Hsla,
    ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathPromptOptions, Pixels, Point, Render, RenderImage, SharedString, Window, canvas, div, fill,
    img, outline, prelude::*, px, rgb,
};
use image::RgbaImage;
use smallvec::smallvec;

use crate::model::{
    BufferSection, Crop, NormPoint, NormRect, Transform, apply_transform, crop_normalized,
    downscale_to_fit,
};
use crate::pdf::{self, PageBitmap};

const PREVIEW_SCALE: f32 = 1.6;
/// PDF points are 1/72 inch; scans in the reference set are 300 DPI.
const SAVE_SCALE: f32 = 300.0 / 72.0;
const THUMBNAIL_SIDE: u32 = 420;

const SIDEBAR_BG: u32 = 0xf8fafc;
const PANEL_BG: u32 = 0xffffff;
const PAGE_BG: u32 = 0x0b1220;
const TEXT: u32 = 0x0f172a;
const MUTED: u32 = 0x64748b;
const BORDER: u32 = 0xdfe5ec;
const ACCENT: u32 = 0x2563eb;
const BUFFER_COLORS: [u32; 8] = [
    0x2563eb, 0x059669, 0xd97706, 0xdc2626, 0x7c3aed, 0xdb2777, 0x0d9488, 0x65a30d,
];

struct PagePreview {
    render: Arc<RenderImage>,
    bitmap: RgbaImage,
}

#[derive(Clone, Copy)]
struct DragSelection {
    start: NormPoint,
    current: NormPoint,
}

#[derive(Clone)]
struct SaveJob {
    crop_id: u64,
    page: usize,
    rect: NormRect,
    transform: Transform,
    buffer_name: String,
}

#[derive(Default)]
struct SaveReport {
    saved: usize,
    errors: Vec<String>,
}

pub struct CropScanApp {
    pdf_path: Option<PathBuf>,
    pdf_bytes: Option<Arc<Vec<u8>>>,
    page_sizes: Vec<(f32, f32)>,
    current_page: usize,
    page_generation: u64,
    page_loading: bool,
    page_error: Option<String>,
    page_preview: Option<PagePreview>,

    buffers: Vec<BufferSection>,
    selected_buffer: usize,
    crops: Vec<Crop>,
    thumbnails: HashMap<u64, Arc<RenderImage>>,
    next_crop_id: u64,

    pending_drag: Option<DragSelection>,
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,

    save_dir: Option<PathBuf>,
    busy: bool,
    status: String,
}

impl CropScanApp {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self {
            pdf_path: None,
            pdf_bytes: None,
            page_sizes: Vec::new(),
            current_page: 0,
            page_generation: 0,
            page_loading: false,
            page_error: None,
            page_preview: None,
            buffers: vec![BufferSection::new(0)],
            selected_buffer: 0,
            crops: Vec::new(),
            thumbnails: HashMap::new(),
            next_crop_id: 1,
            pending_drag: None,
            canvas_bounds: Rc::new(RefCell::new(None)),
            save_dir: default_output_dir(),
            busy: false,
            status: "Open a scanned PDF, then drag boxes around the photos.".into(),
        }
    }

    // ---------------------------------------------------------------------
    // Documents and pages
    // ---------------------------------------------------------------------

    pub fn open_pdf_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current save to finish.".into();
            cx.notify();
            return;
        }

        let bytes = match std::fs::read(&path) {
            Ok(bytes) => Arc::new(bytes),
            Err(err) => {
                self.status = format!("Could not read {}: {err}", path.display());
                cx.notify();
                return;
            }
        };

        match pdf::inspect(&bytes) {
            Ok(page_sizes) => {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("PDF")
                    .to_string();

                self.pdf_path = Some(path);
                self.pdf_bytes = Some(bytes);
                self.page_sizes = page_sizes;
                self.current_page = 0;
                self.page_generation += 1;
                self.page_preview = None;
                self.page_error = None;
                self.page_loading = false;
                self.pending_drag = None;

                self.buffers = vec![BufferSection::new(0)];
                self.selected_buffer = 0;
                self.crops.clear();
                self.thumbnails.clear();
                self.next_crop_id = 1;

                self.status = format!(
                    "Loaded {name} ({} page{}).",
                    self.page_sizes.len(),
                    if self.page_sizes.len() == 1 { "" } else { "s" }
                );
                self.render_current_page(cx);
            }
            Err(err) => {
                self.status = format!("Could not open {}: {err:#}", path.display());
                cx.notify();
            }
        }
    }

    fn render_current_page(&mut self, cx: &mut Context<Self>) {
        let Some(bytes) = self.pdf_bytes.clone() else {
            return;
        };

        let page = self.current_page;
        self.page_generation += 1;
        let generation = self.page_generation;
        self.page_loading = true;
        self.page_error = None;
        self.page_preview = None;
        self.pending_drag = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let rendered = cx
                .background_executor()
                .spawn(async move { pdf::render_page(&bytes, page, PREVIEW_SCALE) })
                .await;

            this.update(cx, |this, cx| {
                if this.page_generation != generation {
                    return;
                }

                this.page_loading = false;
                match rendered.and_then(|bitmap| this.install_page_preview(bitmap)) {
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

    fn install_page_preview(&mut self, bitmap: PageBitmap) -> Result<()> {
        let image = bitmap.to_rgba_image()?;
        let render = render_image(image.clone());
        self.page_preview = Some(PagePreview {
            render,
            bitmap: image,
        });
        Ok(())
    }

    fn previous_page(&mut self, cx: &mut Context<Self>) {
        if self.current_page == 0 || self.page_sizes.is_empty() {
            return;
        }
        self.current_page -= 1;
        self.render_current_page(cx);
    }

    fn next_page(&mut self, cx: &mut Context<Self>) {
        if self.page_sizes.is_empty() || self.current_page + 1 >= self.page_sizes.len() {
            return;
        }
        self.current_page += 1;
        self.render_current_page(cx);
    }

    fn go_to_page(&mut self, page: usize, cx: &mut Context<Self>) {
        if page == self.current_page || page >= self.page_sizes.len() {
            return;
        }
        self.current_page = page;
        self.render_current_page(cx);
    }

    // ---------------------------------------------------------------------
    // File pickers and saving
    // ---------------------------------------------------------------------

    fn pick_pdf(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::from("Open a scanned PDF")),
        });

        cx.spawn(async move |this, cx| match receiver.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    this.update(cx, |this, cx| this.open_pdf_path(path, cx))
                        .ok();
                }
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

    fn pick_save_dir(&mut self, cx: &mut Context<Self>) {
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
                        cx.notify();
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

    fn start_save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }

        let Some(dir) = self.save_dir.clone() else {
            self.status = "Choose an output folder before saving.".into();
            cx.notify();
            return;
        };
        let Some(bytes) = self.pdf_bytes.clone() else {
            self.status = "Open a PDF before saving.".into();
            cx.notify();
            return;
        };
        if self.crops.is_empty() {
            self.status = "There are no selections to save.".into();
            cx.notify();
            return;
        }

        let jobs = self
            .crops
            .iter()
            .filter_map(|crop| {
                let buffer = self.buffers.get(crop.buffer)?;
                Some(SaveJob {
                    crop_id: crop.id,
                    page: crop.page,
                    rect: crop.rect,
                    transform: buffer.transform,
                    buffer_name: buffer.name.clone(),
                })
            })
            .collect::<Vec<_>>();

        self.busy = true;
        self.status = format!("Rendering and saving {} selection(s)...", jobs.len());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { save_crops(&bytes, &jobs, &dir) })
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

    // ---------------------------------------------------------------------
    // Buffers
    // ---------------------------------------------------------------------

    fn add_buffer(&mut self, cx: &mut Context<Self>) {
        let index = self.buffers.len();
        self.buffers.push(BufferSection::new(index));
        self.selected_buffer = index;
        self.status = format!("Added Buffer {}.", index + 1);
        cx.notify();
    }

    fn delete_selected_buffer(&mut self, cx: &mut Context<Self>) {
        if self.buffers.len() <= 1 {
            self.status = "At least one buffer section is required.".into();
            cx.notify();
            return;
        }

        let removed = self.selected_buffer;
        self.buffers.remove(removed);
        for crop in &mut self.crops {
            if crop.buffer == removed {
                crop.buffer = removed.min(self.buffers.len() - 1);
            } else if crop.buffer > removed {
                crop.buffer -= 1;
            }
        }
        self.selected_buffer = removed.min(self.buffers.len() - 1);
        self.rebuild_all_thumbnails();
        self.status = "Removed buffer; its crops were moved to the neighbouring buffer.".into();
        cx.notify();
    }

    fn rotate_selected_buffer(&mut self, clockwise: bool, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(self.selected_buffer) else {
            return;
        };
        if clockwise {
            buffer.transform.rotate_cw();
        } else {
            buffer.transform.rotate_ccw();
        }
        let index = self.selected_buffer;
        self.rebuild_buffer_thumbnails(index);
        cx.notify();
    }

    fn tilt_selected_buffer(&mut self, degrees: f32, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(self.selected_buffer) else {
            return;
        };
        buffer.transform.tilt_by(degrees);
        let index = self.selected_buffer;
        self.rebuild_buffer_thumbnails(index);
        cx.notify();
    }

    fn reset_selected_buffer(&mut self, cx: &mut Context<Self>) {
        let Some(buffer) = self.buffers.get_mut(self.selected_buffer) else {
            return;
        };
        buffer.transform.reset();
        let index = self.selected_buffer;
        self.rebuild_buffer_thumbnails(index);
        cx.notify();
    }

    fn rebuild_buffer_thumbnails(&mut self, buffer_index: usize) {
        let Some(transform) = self
            .buffers
            .get(buffer_index)
            .map(|buffer| buffer.transform)
        else {
            return;
        };

        let items = self
            .crops
            .iter()
            .filter(|crop| crop.buffer == buffer_index)
            .filter_map(|crop| {
                crop.thumb_source
                    .as_ref()
                    .map(|base| (crop.id, base.clone()))
            })
            .collect::<Vec<_>>();

        for (id, base) in items {
            let transformed = apply_transform((*base).clone(), transform);
            self.thumbnails.insert(id, render_image(transformed));
        }
    }

    fn rebuild_all_thumbnails(&mut self) {
        self.thumbnails.clear();
        let items = self
            .crops
            .iter()
            .filter_map(|crop| {
                let buffer = self.buffers.get(crop.buffer)?;
                let base = crop.thumb_source.as_ref()?;
                Some((crop.id, buffer.transform, base.clone()))
            })
            .collect::<Vec<_>>();

        for (id, transform, base) in items {
            let transformed = apply_transform((*base).clone(), transform);
            self.thumbnails.insert(id, render_image(transformed));
        }
    }

    // ---------------------------------------------------------------------
    // Drawing crops
    // ---------------------------------------------------------------------

    fn on_page_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.page_preview.is_none() {
            return;
        }
        let Some(position) = self.normalised_at(event.position, false) else {
            return;
        };

        self.pending_drag = Some(DragSelection {
            start: position,
            current: position,
        });
        self.status = "Drag to size the crop.".into();
        cx.notify();
    }

    fn on_page_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut drag) = self.pending_drag else {
            return;
        };
        let Some(position) = self.normalised_at(event.position, true) else {
            return;
        };
        drag.current = position;
        self.pending_drag = Some(drag);
        cx.notify();
    }

    fn on_page_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mut drag) = self.pending_drag.take() else {
            return;
        };
        let Some(position) = self.normalised_at(event.position, true) else {
            return;
        };
        drag.current = position;

        let rect = NormRect::from_points(drag.start, drag.current);
        let Some(preview) = self.page_preview.as_ref() else {
            return;
        };

        if rect.is_too_small(preview.bitmap.width(), preview.bitmap.height()) {
            self.status = "That crop is too small. Drag a larger rectangle.".into();
            cx.notify();
            return;
        }

        if self
            .crops
            .iter()
            .any(|crop| crop.page == self.current_page && crop.rect.overlaps(&rect))
        {
            self.status = "Crops on the same page may not overlap.".into();
            cx.notify();
            return;
        }

        let Some(thumb_source) = self.make_thumbnail_source(rect) else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        let id = self.next_crop_id;
        self.next_crop_id += 1;
        let buffer = self
            .selected_buffer
            .min(self.buffers.len().saturating_sub(1));
        let buffer_name = self
            .buffers
            .get(buffer)
            .map(|buffer| buffer.name.clone())
            .unwrap_or_else(|| "Buffer".into());

        self.crops.push(Crop {
            id,
            page: self.current_page,
            rect,
            buffer,
            thumb_source: Some(thumb_source.clone()),
        });

        if let Some(buffer_settings) = self.buffers.get(buffer) {
            let transformed = apply_transform((*thumb_source).clone(), buffer_settings.transform);
            self.thumbnails.insert(id, render_image(transformed));
        }

        self.status = format!(
            "Added a selection on page {} to {buffer_name}.",
            self.current_page + 1
        );
        cx.notify();
    }

    fn on_page_mouse_up_out(
        &mut self,
        _event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_drag.take().is_some() {
            self.status = "Selection cancelled: release inside the page image.".into();
            cx.notify();
        }
    }

    fn normalised_at(&self, position: Point<Pixels>, clamp: bool) -> Option<NormPoint> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        if !clamp && !image.contains(&position) {
            return None;
        }

        let x = (position.x - image.left()) / image.size.width;
        let y = (position.y - image.top()) / image.size.height;

        if clamp {
            Some(NormPoint {
                x: x.clamp(0.0, 1.0),
                y: y.clamp(0.0, 1.0),
            })
        } else if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
            Some(NormPoint { x, y })
        } else {
            None
        }
    }

    fn current_page_aspect(&self) -> Option<f32> {
        if let Some((width, height)) = self.page_sizes.get(self.current_page)
            && *width > 0.0
            && *height > 0.0
        {
            return Some(width / height);
        }

        self.page_preview
            .as_ref()
            .map(|preview| preview.bitmap.width() as f32 / preview.bitmap.height().max(1) as f32)
    }

    fn make_thumbnail_source(&self, rect: NormRect) -> Option<Arc<RgbaImage>> {
        let preview = self.page_preview.as_ref()?;
        let crop = crop_normalized(&preview.bitmap, rect)?;
        Some(Arc::new(downscale_to_fit(crop, THUMBNAIL_SIDE)))
    }

    fn remove_crop(&mut self, id: u64, cx: &mut Context<Self>) {
        self.crops.retain(|crop| crop.id != id);
        self.thumbnails.remove(&id);
        self.status = "Removed the selection.".into();
        cx.notify();
    }

    // ---------------------------------------------------------------------
    // UI
    // ---------------------------------------------------------------------

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let mut content = div().flex().flex_col().gap_4().p_4().text_color(rgb(TEXT));

        // Document picker
        let mut document_section = div().flex().flex_col().gap_2();
        if let Some(path) = &self.pdf_path {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("PDF")
                .to_string();
            document_section = document_section
                .child(section_label("DOCUMENT"))
                .child(div().text_sm().child(name))
                .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                    "{} page{}",
                    self.page_sizes.len(),
                    if self.page_sizes.len() == 1 { "" } else { "s" }
                )));
        } else {
            document_section = document_section.child(section_label("DOCUMENT")).child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("No PDF open yet."),
            );
        }
        document_section = document_section.child(
            action_button("Open PDF...", !self.busy)
                .id("sidebar-open-pdf")
                .on_click(cx.listener(|this, _, _, cx| this.pick_pdf(cx))),
        );
        content = content.child(document_section);

        // Buffers heading + list
        content = content.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(section_label("BUFFER SECTIONS"))
                .child(
                    action_button("Add buffer", !self.busy)
                        .id("add-buffer")
                        .on_click(cx.listener(|this, _, _, cx| this.add_buffer(cx))),
                ),
        );

        let mut buffer_rows = Vec::new();
        for (index, buffer) in self.buffers.iter().enumerate() {
            let count = self
                .crops
                .iter()
                .filter(|crop| crop.buffer == index)
                .count();
            let selected = index == self.selected_buffer;
            let color = buffer_color(index);
            let row = div()
                .id(("buffer-row", index))
                .flex()
                .items_center()
                .justify_between()
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(if selected {
                    color.opacity(0.8)
                } else {
                    rgb(BORDER).into()
                })
                .bg(if selected {
                    color.opacity(0.08)
                } else {
                    rgb(PANEL_BG).into()
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_buffer = index;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(color))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(buffer.name.clone()),
                        ),
                )
                .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                    "{} crop{}",
                    count,
                    if count == 1 { "" } else { "s" }
                )))
                .into_any_element();
            buffer_rows.push(row);
        }
        content = content.child(div().flex().flex_col().gap_2().children(buffer_rows));

        // Selected buffer transform controls
        if let Some(buffer) = self.buffers.get(self.selected_buffer) {
            let transform = buffer.transform;
            let can_delete = self.buffers.len() > 1 && !self.busy;
            let controls =
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_md()
                    .bg(rgb(PANEL_BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(MUTED))
                                    .child("OUTPUT ORIENTATION"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(format!("{} deg", transform.rotation_degrees())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                action_button("Rotate -90", !self.busy)
                                    .id(("rotate-ccw", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rotate_selected_buffer(false, cx)
                                    })),
                            )
                            .child(
                                action_button("Rotate +90", !self.busy)
                                    .id(("rotate-cw", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rotate_selected_buffer(true, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_xs().text_color(rgb(MUTED)).child("Tilt"))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{:+.1} deg", transform.tilt_degrees)),
                            )
                            .child(div().flex_1())
                            .child(
                                action_button("Reset", !self.busy)
                                    .id(("transform-reset", self.selected_buffer))
                                    .on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.reset_selected_buffer(cx)
                                        }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                action_button("-5", !self.busy)
                                    .id(("tilt-minus-5", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tilt_selected_buffer(-5.0, cx)
                                    })),
                            )
                            .child(
                                action_button("-0.5", !self.busy)
                                    .id(("tilt-minus", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tilt_selected_buffer(-0.5, cx)
                                    })),
                            )
                            .child(
                                action_button("+0.5", !self.busy)
                                    .id(("tilt-plus", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tilt_selected_buffer(0.5, cx)
                                    })),
                            )
                            .child(
                                action_button("+5", !self.busy)
                                    .id(("tilt-plus-5", self.selected_buffer))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.tilt_selected_buffer(5.0, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Rotation and tilt apply to every crop in this buffer."),
                    )
                    .child(
                        action_button("Delete this buffer", can_delete)
                            .id(("delete-buffer", self.selected_buffer))
                            .when(can_delete, |button| {
                                button.on_click(
                                    cx.listener(|this, _, _, cx| this.delete_selected_buffer(cx)),
                                )
                            }),
                    );
            content = content.child(controls);
        }

        // Selections in the selected buffer
        let selection_count = self
            .crops
            .iter()
            .filter(|crop| crop.buffer == self.selected_buffer)
            .count();
        content = content.child(
            div().flex().flex_col().gap_2().child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(section_label("SELECTIONS IN BUFFER"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(format!("{selection_count}")),
                    ),
            ),
        );

        if selection_count == 0 {
            content = content.child(
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("Drag a rectangle on the page to add a crop to this buffer."),
            );
        } else {
            let mut crop_rows = Vec::new();
            for crop in self
                .crops
                .iter()
                .filter(|crop| crop.buffer == self.selected_buffer)
            {
                let id = crop.id;
                let page = crop.page;
                let thumb = self.thumbnails.get(&id).cloned();
                let thumbnail = match thumb {
                    Some(thumb) => img(ImageSource::Render(thumb))
                        .w(px(64.0))
                        .h(px(64.0))
                        .object_fit(ObjectFit::Contain)
                        .rounded_md()
                        .into_any_element(),
                    None => div()
                        .w(px(64.0))
                        .h(px(64.0))
                        .rounded_md()
                        .bg(rgb(0xe2e8f0))
                        .into_any_element(),
                };

                crop_rows.push(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .p_2()
                        .rounded_md()
                        .bg(rgb(PANEL_BG))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .child(thumbnail)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .flex_1()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(format!("Page {}", page + 1)),
                                )
                                .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                                    "{:.0}% x {:.0}%",
                                    crop.rect.w * 100.0,
                                    crop.rect.h * 100.0
                                )))
                                .child(
                                    action_button("Show page", !self.busy)
                                        .id(("show-crop-page", id))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.go_to_page(page, cx)
                                        })),
                                ),
                        )
                        .child(
                            action_button("Remove", !self.busy)
                                .id(("remove-crop", id))
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.remove_crop(id, cx)),
                                ),
                        )
                        .into_any_element(),
                );
            }
            content = content.child(div().flex().flex_col().gap_2().children(crop_rows));
        }

        // Output folder
        let output_text = self
            .save_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "No output folder selected yet.".into());
        content = content.child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(section_label("OUTPUT FOLDER"))
                .child(div().text_xs().text_color(rgb(MUTED)).child(output_text))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            action_button("Choose folder...", !self.busy)
                                .id("choose-output-dir")
                                .on_click(cx.listener(|this, _, _, cx| this.pick_save_dir(cx))),
                        )
                        .child(
                            action_button("Open folder", self.save_dir.is_some())
                                .id("open-output-dir")
                                .when(self.save_dir.is_some(), |button| {
                                    button.on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(dir) = &this.save_dir {
                                            let _ = std::fs::create_dir_all(dir);
                                            cx.reveal_path(dir);
                                        }
                                    }))
                                }),
                        ),
                ),
        );

        div()
            .h_full()
            .w(px(380.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(SIDEBAR_BG))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(TEXT))
                            .child("CropScan"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Scanned pages in. Straightened images out."),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(
                div()
                    .p_3()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(PANEL_BG))
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.busy { rgb(ACCENT) } else { rgb(MUTED) })
                            .child(self.status.clone()),
                    ),
            )
    }

    fn render_main(&self, cx: &mut Context<Self>) -> Div {
        let has_pdf = self.pdf_bytes.is_some();
        let has_previous = has_pdf && self.current_page > 0;
        let has_next = has_pdf && self.current_page + 1 < self.page_sizes.len();
        let page_label = if has_pdf {
            format!(
                "Page {} of {}",
                self.current_page + 1,
                self.page_sizes.len()
            )
        } else {
            "No PDF open".into()
        };

        let previous = action_button("< Previous", has_previous);
        let previous = if has_previous {
            previous
                .id("previous-page")
                .on_click(cx.listener(|this, _, _, cx| this.previous_page(cx)))
        } else {
            previous.id("previous-page")
        };

        let next = action_button("Next >", has_next);
        let next = if has_next {
            next.id("next-page")
                .on_click(cx.listener(|this, _, _, cx| this.next_page(cx)))
        } else {
            next.id("next-page")
        };

        let can_save = !self.busy && !self.crops.is_empty() && self.save_dir.is_some();
        let save_label = if self.busy {
            "Saving...".to_string()
        } else {
            format!("Save all ({})", self.crops.len())
        };
        let save = action_button(save_label, can_save)
            .id("save-all")
            .bg(if can_save { rgb(ACCENT) } else { rgb(0xe2e8f0) })
            .border_color(if can_save { rgb(ACCENT) } else { rgb(BORDER) })
            .text_color(if can_save {
                gpui::white()
            } else {
                rgb(MUTED).into()
            })
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.start_save(cx)))
            });

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(PAGE_BG))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(rgb(PANEL_BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .text_color(rgb(TEXT))
                    .child(previous)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(page_label),
                    )
                    .child(next)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Drag a rectangle around a photo. Selections may not overlap."),
                    )
                    .child(save),
            )
            .child(div().flex_1().min_h_0().p_4().child(self.render_viewer(cx)))
    }

    fn render_viewer(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.pdf_bytes.is_none() {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(gpui::white())
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Open a scanned PDF to begin"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x94a3b8))
                        .child("The original scan is rendered at high resolution when saving."),
                )
                .child(
                    action_button("Open PDF...", true)
                        .id("welcome-open-pdf")
                        .on_click(cx.listener(|this, _, _, cx| this.pick_pdf(cx))),
                )
                .into_any_element();
        }

        if let Some(error) = &self.page_error {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(gpui::white())
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Could not render this page"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0xfca5a5))
                        .child(error.clone()),
                )
                .into_any_element();
        }

        if self.page_loading || self.page_preview.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(rgb(0x94a3b8))
                .child(format!("Rendering page {}...", self.current_page + 1))
                .into_any_element();
        }

        self.page_canvas(cx)
    }

    fn page_canvas(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = self.page_preview.as_ref() else {
            return div().into_any_element();
        };

        let aspect = self.current_page_aspect().unwrap_or(1.0);
        let page_render = preview.render.clone();
        let crops = self
            .crops
            .iter()
            .filter(|crop| crop.page == self.current_page)
            .map(|crop| (crop.rect, crop.buffer))
            .collect::<Vec<_>>();

        let drag_rect = self
            .pending_drag
            .map(|drag| NormRect::from_points(drag.start, drag.current));
        let drag_overlaps = drag_rect
            .map(|rect| {
                self.crops
                    .iter()
                    .any(|crop| crop.page == self.current_page && crop.rect.overlaps(&rect))
            })
            .unwrap_or(false);

        let bounds_cell = self.canvas_bounds.clone();
        let canvas_element = canvas(
            move |bounds, _, _| {
                *bounds_cell.borrow_mut() = Some(bounds);
            },
            move |bounds, _, window, _| {
                let image_bounds = fit_bounds(bounds, aspect);
                let _ = window.paint_image(
                    image_bounds,
                    image_bounds,
                    Corners::default(),
                    page_render.clone(),
                    0,
                    false,
                );

                for (rect, buffer_index) in &crops {
                    let crop_bounds = norm_to_bounds(image_bounds, *rect);
                    let color = buffer_color(*buffer_index);
                    window.paint_quad(fill(crop_bounds, color.opacity(0.12)));
                    window.paint_quad(outline(crop_bounds, color, BorderStyle::Solid));
                }

                if let Some(rect) = drag_rect {
                    let crop_bounds = norm_to_bounds(image_bounds, rect);
                    let color = if drag_overlaps {
                        rgb(0xef4444)
                    } else {
                        rgb(0x60a5fa)
                    };
                    window.paint_quad(fill(crop_bounds, color.opacity(0.22)));
                    window.paint_quad(outline(crop_bounds, color, BorderStyle::Solid));
                }
            },
        )
        .size_full();

        div()
            .size_full()
            .relative()
            .cursor(CursorStyle::Crosshair)
            .child(canvas_element)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_page_mouse_down))
            .on_mouse_move(cx.listener(Self::on_page_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_page_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_page_mouse_up_out))
            .into_any_element()
    }
}

impl Render for CropScanApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = self.render_sidebar(cx);
        let main = self.render_main(cx);
        div()
            .size_full()
            .flex()
            .flex_row()
            .bg(rgb(PAGE_BG))
            .child(sidebar)
            .child(main)
    }
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

fn default_output_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .map(|home| home.join("Pictures").join("CropScan"))
}

fn section_label(text: &'static str) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(MUTED))
        .child(text)
}

fn action_button(label: impl Into<SharedString>, enabled: bool) -> Div {
    let button = div()
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(rgb(BORDER))
        .bg(rgb(PANEL_BG))
        .text_xs()
        .text_color(rgb(TEXT))
        .child(label.into());

    if enabled {
        button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(0xf1f5f9)))
    } else {
        button.opacity(0.4)
    }
}

fn buffer_color(index: usize) -> Hsla {
    rgb(BUFFER_COLORS[index % BUFFER_COLORS.len()]).into()
}

fn fit_bounds(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    let available_width = bounds.size.width.as_f32().max(1.0);
    let available_height = bounds.size.height.as_f32().max(1.0);
    let available_aspect = available_width / available_height;

    let (width, height) = if available_aspect > aspect {
        (available_height * aspect, available_height)
    } else {
        (available_width, available_width / aspect)
    };

    Bounds::centered_at(bounds.center(), gpui::size(px(width), px(height)))
}

fn norm_to_bounds(image_bounds: Bounds<Pixels>, rect: NormRect) -> Bounds<Pixels> {
    Bounds::new(
        Point::new(
            image_bounds.origin.x + px(rect.x * image_bounds.size.width.as_f32()),
            image_bounds.origin.y + px(rect.y * image_bounds.size.height.as_f32()),
        ),
        gpui::size(
            px(rect.w * image_bounds.size.width.as_f32()),
            px(rect.h * image_bounds.size.height.as_f32()),
        ),
    )
}

fn render_image(mut image: RgbaImage) -> Arc<RenderImage> {
    // GPUI expects BGRA in RenderImage; hayro and `image` give us RGBA.
    for pixel in image.as_mut().as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Arc::new(RenderImage::new(smallvec![image::Frame::new(image)]))
}

fn save_crops(bytes: &Arc<Vec<u8>>, jobs: &[SaveJob], dir: &Path) -> Result<SaveReport> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("could not create output folder {}", dir.display()))?;

    let mut by_page: BTreeMap<usize, Vec<&SaveJob>> = BTreeMap::new();
    for job in jobs {
        by_page.entry(job.page).or_default().push(job);
    }

    let mut report = SaveReport::default();
    for (page, page_jobs) in by_page {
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

        for job in page_jobs {
            let Some(crop) = crop_normalized(&page_image, job.rect) else {
                report.errors.push(format!(
                    "crop {} on page {}: empty crop",
                    job.crop_id,
                    page + 1
                ));
                continue;
            };
            let output = apply_transform(crop, job.transform);
            let filename = format!(
                "{}_page-{:03}_crop-{:03}.png",
                slugify(&job.buffer_name),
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
    }

    Ok(report)
}

fn format_errors(errors: &[String]) -> String {
    if errors.is_empty() {
        String::new()
    } else {
        format!(" First error: {}", errors[0])
    }
}

fn slugify(name: &str) -> String {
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
    if output.is_empty() {
        "buffer".into()
    } else {
        output
    }
}

fn unique_path(path: PathBuf) -> PathBuf {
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
