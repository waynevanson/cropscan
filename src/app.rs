use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyElement, BorderStyle, Bounds, ClickEvent, Context, Corners, CursorStyle, Decorations, Div,
    FontWeight, Hsla, ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PathPromptOptions, Pixels, Point, Render, RenderImage, ResizeEdge, SharedString,
    Stateful, Subscription, Task, Window, WindowAppearance, WindowBounds, canvas, div, fill, img,
    outline, prelude::*, px, rgb,
};
use image::RgbaImage;
use smallvec::smallvec;

use crate::model::{
    BufferSection, Crop, MAX_ZOOM, MIN_ZOOM, NormPoint, NormRect, ThumbSource, Transform,
    apply_transform_with_focus, downscale_to_fit, zoomed_rect,
};
use crate::pdf::{self, PageBitmap};
use crate::project::{self, ProjectDocumentSnapshot, ProjectSelection, ProjectSnapshot};
use crate::window_state;

/// Page previews are rendered at this many pixels per PDF point, multiplied by
/// the window scale factor so the page stays crisp on HiDPI displays.
const BASE_PREVIEW_SCALE: f32 = 1.6;
/// Caps the preview render so one page stays inside a sane memory budget.
const MAX_PREVIEW_SCALE: f32 = 3.2;
/// PDF points are 1/72 inch; scans in the reference set are 300 DPI.
const SAVE_SCALE: f32 = 300.0 / 72.0;
/// Recently viewed selections keep their 300 DPI renders around so moving
/// between them does not start the PDF renderer again.
const DETAIL_CACHE_MAX_ENTRIES: usize = 128;
/// The cache may grow to this size, but only as far as the system's available
/// memory allows. A full-page crop at 300 DPI can be tens of megabytes.
const DETAIL_CACHE_MAX_BUDGET: usize = 1024 * 1024 * 1024;
/// Used when the platform does not expose available memory.
const DETAIL_CACHE_FALLBACK_BUDGET: usize = 256 * 1024 * 1024;
const THUMBNAIL_SIDE: u32 = 420;
const MIN_SIDEBAR_WIDTH: f32 = 260.0;
const MAX_SIDEBAR_WIDTH: f32 = 640.0;
const MIN_MAIN_WIDTH: f32 = 360.0;
const MIN_ACCORDION_HEIGHT: f32 = 80.0;
const MAX_ACCORDION_HEIGHT: f32 = 760.0;

const BUFFER_COLORS: [u32; 8] = [
    0x2563eb, 0x059669, 0xd97706, 0xdc2626, 0x7c3aed, 0xdb2777, 0x0d9488, 0x65a30d,
];

struct PdfDocument {
    id: u64,
    name: String,
    source_path: Option<PathBuf>,
    page_sizes: Vec<(f32, f32)>,
    bytes: Arc<Vec<u8>>,
}

struct PagePreview {
    render: Arc<RenderImage>,
    bitmap: RgbaImage,
}

/// A page bitmap kept around while the selection viewer is open, so zone
/// changes can produce live previews even when the PDF is on another page.
struct SelectionPagePreview {
    document_id: u64,
    page: usize,
    bitmap: RgbaImage,
}

/// A high-resolution selection preview rendered straight from the PDF, so the
/// selection page shows the same pixels the exporter writes.
struct DetailImage {
    crop_id: u64,
    /// Untransformed page pixels at `SAVE_SCALE`, including the zoom-out context.
    base: Arc<RgbaImage>,
    /// The selection's pixel dimensions inside `base`, before quarter turns.
    selection_width: u32,
    selection_height: u32,
    /// `base` with the selection transformation applied.
    render: Arc<RenderImage>,
}

/// A least-recently-used cache of 300 DPI selection renders.
struct DetailCache {
    entries: HashMap<u64, DetailImage>,
    order: VecDeque<u64>,
    estimated_bytes: usize,
    budget_bytes: usize,
}

impl DetailCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            estimated_bytes: 0,
            budget_bytes: detail_cache_budget(),
        }
    }

    fn contains(&self, id: u64) -> bool {
        self.entries.contains_key(&id)
    }

    fn get(&self, id: u64) -> Option<&DetailImage> {
        self.entries.get(&id)
    }

    fn get_mut(&mut self, id: u64) -> Option<&mut DetailImage> {
        self.entries.get_mut(&id)
    }

    fn touch(&mut self, id: u64) {
        if !self.entries.contains_key(&id) {
            return;
        }
        self.order.retain(|cached| *cached != id);
        self.order.push_back(id);
    }

    fn insert(&mut self, detail: DetailImage) {
        let id = detail.crop_id;
        self.remove(id);
        self.estimated_bytes = self
            .estimated_bytes
            .saturating_add(detail_estimated_bytes(&detail));
        self.order.push_back(id);
        self.entries.insert(id, detail);

        while self.entries.len() > 1
            && (self.entries.len() > DETAIL_CACHE_MAX_ENTRIES
                || self.estimated_bytes > self.budget_bytes)
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.remove(oldest);
        }
    }

    fn remove(&mut self, id: u64) {
        if let Some(detail) = self.entries.remove(&id) {
            self.estimated_bytes = self
                .estimated_bytes
                .saturating_sub(detail_estimated_bytes(&detail));
            self.order.retain(|cached| *cached != id);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.estimated_bytes = 0;
    }
}

fn detail_estimated_bytes(detail: &DetailImage) -> usize {
    // The base bitmap and the GPUI render are separate CPU-side copies.
    detail.base.as_raw().len().saturating_mul(2)
}

fn detail_cache_budget() -> usize {
    available_memory_bytes()
        .map(|available| available / 2)
        .unwrap_or(DETAIL_CACHE_FALLBACK_BUDGET)
        .min(DETAIL_CACHE_MAX_BUDGET)
}

fn available_memory_bytes() -> Option<usize> {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    let available = system.available_memory();
    (available > 0)
        .then(|| usize::try_from(available).ok())
        .flatten()
}

#[derive(Clone, Copy)]
struct DragSelection {
    start: NormPoint,
    current: NormPoint,
    out_of_bounds: bool,
}

/// One of the eight grips on a crop rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

impl CropHandle {
    const ALL: [Self; 8] = [
        Self::TopLeft,
        Self::Top,
        Self::TopRight,
        Self::Right,
        Self::BottomRight,
        Self::Bottom,
        Self::BottomLeft,
        Self::Left,
    ];

    fn moves_left(self) -> bool {
        matches!(self, Self::TopLeft | Self::Left | Self::BottomLeft)
    }

    fn moves_right(self) -> bool {
        matches!(self, Self::TopRight | Self::Right | Self::BottomRight)
    }

    fn moves_top(self) -> bool {
        matches!(self, Self::TopLeft | Self::Top | Self::TopRight)
    }

    fn moves_bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::Bottom | Self::BottomRight)
    }

    fn cursor(self) -> CursorStyle {
        match self {
            Self::TopLeft | Self::BottomRight => CursorStyle::ResizeUpLeftDownRight,
            Self::TopRight | Self::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
            Self::Top | Self::Bottom => CursorStyle::ResizeUpDown,
            Self::Left | Self::Right => CursorStyle::ResizeLeftRight,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct CropResize {
    crop_id: u64,
    handle: CropHandle,
    start: NormPoint,
    original: NormRect,
    current: NormRect,
    out_of_bounds: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewState {
    buffer: Option<usize>,
    selection: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccordionKind {
    ProjectOutput,
    PdfFiles,
    BufferSelections,
}

impl AccordionKind {
    fn index(self) -> usize {
        match self {
            Self::ProjectOutput => 0,
            Self::PdfFiles => 1,
            Self::BufferSelections => 2,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct AccordionResize {
    kind: AccordionKind,
    start_y: f32,
    start_height: f32,
}

#[derive(Clone, Copy, Debug)]
struct CropMove {
    crop_id: u64,
    start: NormPoint,
    original: NormRect,
    current: NormRect,
    out_of_bounds: bool,
}

#[derive(Clone, Copy, Debug)]
struct CanvasContextMenu {
    crop_id: u64,
    position: Point<Pixels>,
}

#[derive(Clone, Copy, Debug)]
struct SelectionPanDrag {
    crop_id: u64,
    start: Point<Pixels>,
    base: NormRect,
    effective: NormRect,
    image_aspect: f32,
}

#[derive(Clone)]
struct SaveJob {
    crop_id: u64,
    document_id: u64,
    document_name: String,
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

#[derive(Clone, Copy)]
struct Theme {
    sidebar_bg: Hsla,
    panel_bg: Hsla,
    page_bg: Hsla,
    text: Hsla,
    muted: Hsla,
    border: Hsla,
    accent: Hsla,
    hover: Hsla,
    disabled_bg: Hsla,
    subtle_bg: Hsla,
    viewer_text: Hsla,
    viewer_muted: Hsla,
    error: Hsla,
}

impl Theme {
    fn from_appearance(appearance: WindowAppearance) -> Self {
        let dark = matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );

        if dark {
            Self {
                sidebar_bg: color(0x0f172a),
                panel_bg: color(0x1e293b),
                page_bg: color(0x020617),
                text: color(0xe2e8f0),
                muted: color(0x94a3b8),
                border: color(0x334155),
                accent: color(0x3b82f6),
                hover: color(0x334155),
                disabled_bg: color(0x1e293b),
                subtle_bg: color(0x334155),
                viewer_text: color(0xf8fafc),
                viewer_muted: color(0x94a3b8),
                error: color(0xfca5a5),
            }
        } else {
            Self {
                sidebar_bg: color(0xf8fafc),
                panel_bg: color(0xffffff),
                page_bg: color(0xe2e8f0),
                text: color(0x0f172a),
                muted: color(0x64748b),
                border: color(0xdfe5ec),
                accent: color(0x2563eb),
                hover: color(0xf1f5f9),
                disabled_bg: color(0xe2e8f0),
                subtle_bg: color(0xf1f5f9),
                viewer_text: color(0x0f172a),
                viewer_muted: color(0x475569),
                error: color(0xb91c1c),
            }
        }
    }
}

pub struct CropScanApp {
    project_dir: Option<PathBuf>,
    dirty: bool,
    revision: u64,
    project_generation: u64,

    documents: Vec<PdfDocument>,
    current_document_id: Option<u64>,
    next_document_id: u64,
    current_page: usize,
    /// Last viewed page for each imported PDF. The current document's page is
    /// mirrored in `current_page` while it is active.
    document_pages: HashMap<u64, usize>,
    hovered_document: Option<u64>,
    page_generation: u64,
    page_loading: bool,
    page_error: Option<String>,
    page_preview: Option<PagePreview>,
    /// Pixels per PDF point used for page previews, derived from the window
    /// scale factor so HiDPI displays are not fed an upscaled bitmap.
    preview_scale: f32,
    selection_page_preview: Option<SelectionPagePreview>,
    selection_preview_generation: u64,

    buffers: Vec<BufferSection>,
    crops: Vec<Crop>,
    /// Low-resolution renders for the buffer grid.
    thumbnails: HashMap<u64, Arc<RenderImage>>,
    /// Recently viewed 300 DPI renders, keyed by selection id.
    detail_cache: DetailCache,
    /// The full-resolution image currently shown in the selection view. While a
    /// different selection renders, this stays on screen instead of its blurry
    /// thumbnail.
    detail_placeholder: Option<Arc<RenderImage>>,
    detail_loading: Option<u64>,
    detail_generation: u64,
    next_crop_id: u64,

    pending_drag: Option<DragSelection>,
    active_resize: Option<CropResize>,
    active_move: Option<CropMove>,
    hover_handle: Option<(u64, CropHandle)>,
    hover_crop: Option<u64>,
    context_menu: Option<CanvasContextMenu>,
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_drag_crop: Option<u64>,
    zoom_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    zoom_drag_crop: Option<u64>,
    selection_viewer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    selection_pan: Option<SelectionPanDrag>,
    open_selection: Option<u64>,
    open_buffer: Option<usize>,
    view_history: Vec<ViewState>,
    project_output_expanded: bool,
    pdf_files_expanded: bool,
    buffer_selections_expanded: bool,
    sidebar_width: f32,
    sidebar_resize_start: Option<(f32, f32)>,
    accordion_heights: [f32; 3],
    accordion_resize: Option<AccordionResize>,

    save_dir: Option<PathBuf>,
    busy: bool,
    saving_project: bool,
    status: String,
    last_title: Option<String>,
    last_window_bounds: Option<WindowBounds>,
    window_bounds_save_task: Option<Task<()>>,
    _appearance_subscription: Subscription,
    _bounds_subscription: Subscription,
    _activation_subscription: Subscription,
    _release_subscription: Subscription,
}

impl CropScanApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance_subscription = cx.observe_window_appearance(window, |_, _, cx| cx.notify());
        let bounds_subscription = cx.observe_window_bounds(window, |this, window, cx| {
            this.remember_window_bounds(window, cx)
        });
        let activation_subscription = cx.observe_window_activation(window, |_, _, cx| cx.notify());
        let last_window_bounds = Some(window.window_bounds());
        window.on_window_should_close(cx, |window, _| {
            if let Err(err) = window_state::save(window.window_bounds()) {
                log::warn!("failed to save window state: {err:#}");
            }
            true
        });
        let release_subscription = cx.on_release(|this, _| {
            if let Some(bounds) = this.last_window_bounds
                && let Err(err) = window_state::save(bounds)
            {
                log::warn!("failed to save window state: {err:#}");
            }
        });

        Self {
            project_dir: None,
            dirty: false,
            revision: 0,
            project_generation: 0,
            documents: Vec::new(),
            current_document_id: None,
            next_document_id: 1,
            current_page: 0,
            document_pages: HashMap::new(),
            hovered_document: None,
            page_generation: 0,
            page_loading: false,
            page_error: None,
            page_preview: None,
            preview_scale: preview_scale_for(window),
            selection_page_preview: None,
            selection_preview_generation: 0,
            buffers: vec![BufferSection::new(0)],
            crops: Vec::new(),
            thumbnails: HashMap::new(),
            detail_cache: DetailCache::new(),
            detail_placeholder: None,
            detail_loading: None,
            detail_generation: 0,
            next_crop_id: 1,
            pending_drag: None,
            active_resize: None,
            active_move: None,
            hover_handle: None,
            hover_crop: None,
            context_menu: None,
            canvas_bounds: Rc::new(RefCell::new(None)),
            tilt_slider_bounds: Rc::new(RefCell::new(None)),
            tilt_drag_crop: None,
            zoom_slider_bounds: Rc::new(RefCell::new(None)),
            zoom_drag_crop: None,
            selection_viewer_bounds: Rc::new(RefCell::new(None)),
            selection_pan: None,
            open_selection: None,
            open_buffer: None,
            view_history: Vec::new(),
            project_output_expanded: true,
            pdf_files_expanded: true,
            buffer_selections_expanded: true,
            sidebar_width: 400.0,
            sidebar_resize_start: None,
            accordion_heights: [260.0, 240.0, 380.0],
            accordion_resize: None,
            save_dir: default_output_dir(),
            busy: false,
            saving_project: false,
            status: "Open or create a project, then import one or more scanned PDFs.".into(),
            last_title: None,
            last_window_bounds,
            window_bounds_save_task: None,
            _appearance_subscription: appearance_subscription,
            _bounds_subscription: bounds_subscription,
            _activation_subscription: activation_subscription,
            _release_subscription: release_subscription,
        }
    }

    fn remember_window_bounds(&mut self, window: &Window, cx: &mut Context<Self>) {
        let bounds = window.window_bounds();
        self.last_window_bounds = Some(bounds);
        self.window_bounds_save_task = Some(cx.spawn(async move |_this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(350))
                .await;
            cx.background_executor()
                .spawn(async move {
                    if let Err(err) = window_state::save(bounds) {
                        log::warn!("failed to save window state: {err:#}");
                    }
                })
                .await;
        }));
    }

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

    pub fn save_project(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Please wait for the current operation to finish.".into();
            cx.notify();
            return;
        }

        let Some(dir) = self.project_dir.clone() else {
            self.pick_save_project_folder(cx);
            return;
        };
        self.save_project_to(dir, cx);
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

    fn pick_save_project_folder(&mut self, cx: &mut Context<Self>) {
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

    fn save_project_to(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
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

    fn open_project_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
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

    fn install_loaded_project(&mut self, loaded: project::LoadedProject, cx: &mut Context<Self>) {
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
        self.hover_handle = None;
        self.hover_crop = None;
        self.context_menu = None;
        self.tilt_drag_crop = None;
        self.tilt_slider_bounds.borrow_mut().take();
        self.zoom_drag_crop = None;
        self.zoom_slider_bounds.borrow_mut().take();
        self.selection_pan = None;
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
        cx.notify();
    }

    fn project_snapshot(&self) -> ProjectSnapshot {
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

    fn persist_project(&mut self) -> Result<()> {
        let Some(dir) = self.project_dir.clone() else {
            bail!("choose a project folder first");
        };
        let snapshot = self.project_snapshot();
        project::save(&dir, &snapshot, false)?;
        self.dirty = false;
        Ok(())
    }

    fn mark_dirty(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.revision = self.revision.wrapping_add(1);
        if !self.saving_project
            && self.project_dir.is_some()
            && let Err(err) = self.persist_project()
        {
            self.status = format!("Could not save the project: {err:#}");
            log::warn!("failed to auto-save project: {err:#}");
        }
        cx.notify();
    }

    fn window_title(&self) -> String {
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

    fn import_pdf_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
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

    fn remove_document(&mut self, document_id: u64, cx: &mut Context<Self>) {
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
        for crop_id in &removed_crops {
            self.detail_cache.remove(*crop_id);
        }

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
                self.hover_handle = None;
                self.hover_crop = None;
                self.context_menu = None;
            }
        }

        self.status = format!(
            "Removed {removed_name} and its {} selection(s).",
            removed_crops.len()
        );
        self.mark_dirty(cx);
    }

    fn select_document(&mut self, document_id: u64, cx: &mut Context<Self>) {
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
        self.view_history.clear();
        self.render_current_page(cx);
        self.mark_dirty(cx);
    }

    fn remember_current_page(&mut self) {
        if let Some(document_id) = self.current_document_id {
            self.document_pages.insert(document_id, self.current_page);
        }
    }

    fn document_page(&self, document_id: u64) -> usize {
        if self.current_document_id == Some(document_id) {
            self.current_page
        } else {
            self.document_pages.get(&document_id).copied().unwrap_or(0)
        }
    }

    fn go_to_document_page(&mut self, document_id: u64, page: usize, cx: &mut Context<Self>) {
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
        self.render_current_page(cx);
        self.mark_dirty(cx);
    }

    fn active_document(&self) -> Option<&PdfDocument> {
        let id = self.current_document_id?;
        self.documents.iter().find(|document| document.id == id)
    }

    fn active_page_count(&self) -> Option<usize> {
        self.active_document()
            .map(|document| document.page_sizes.len())
    }

    fn render_current_page(&mut self, cx: &mut Context<Self>) {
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
            self.pending_drag = None;
            self.active_resize = None;
            self.active_move = None;
            self.hover_handle = None;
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
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.hover_handle = None;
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

    fn install_page_preview(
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
        Ok(())
    }

    /// Fills in the low-resolution crop sources used by the buffer grid. The
    /// selection page renders its own full-resolution image instead.
    fn install_page_thumb_sources(&mut self, document_id: u64, page: usize, image: &RgbaImage) {
        let mut changed_buffers = Vec::new();
        for crop in &mut self.crops {
            if crop.document_id == document_id
                && crop.page == page
                && crop.thumb_source.is_none()
                && let Some(source) = thumbnail_source_from_image(image, crop.effective_rect())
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

    fn page_needs_thumbnails(&self, document_id: u64, page: usize) -> bool {
        self.crops.iter().any(|crop| {
            crop.document_id == document_id && crop.page == page && crop.thumb_source.is_none()
        })
    }

    fn hydrate_missing_thumbnails(&mut self, cx: &mut Context<Self>) {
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

    // ---------------------------------------------------------------------
    // Selection page rendering
    // ---------------------------------------------------------------------

    /// Returns the image the selection page should show: the full-resolution
    /// render when it is ready, or whatever was last on screen while a new
    /// selection renders. Slider drags still use the low-resolution thumbnail.
    fn detail_render(&self, id: u64) -> Option<Arc<RenderImage>> {
        let cached = self
            .detail_cache
            .get(id)
            .map(|detail| detail.render.clone());
        let dragging = self.tilt_drag_crop == Some(id)
            || self.zoom_drag_crop == Some(id)
            || self.selection_pan.is_some_and(|pan| pan.crop_id == id);
        if dragging && let Some(render) = cached.clone() {
            return self.thumbnails.get(&id).cloned().or(Some(render));
        }

        cached.or_else(|| self.detail_placeholder.clone())
    }

    /// Captures the full-resolution image currently visible in the selection
    /// view so it can stay on screen while a different selection renders.
    /// Entering the selection view from the buffer clears the fallback instead
    /// of showing an unrelated selection.
    fn remember_visible_detail(&mut self) {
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

    fn ensure_selection_page_preview(&mut self, id: u64, cx: &mut Context<Self>) {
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
                    .and_then(|crop| thumbnail_source_from_image(&image, crop.effective_rect()));
                this.selection_page_preview = Some(SelectionPagePreview {
                    document_id,
                    page,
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
    fn request_detail_image(&mut self, id: u64, cx: &mut Context<Self>) {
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
                        pdf::render_page_selection(&bytes, page, SAVE_SCALE, rect, 1.0)?;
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

    fn install_detail_image(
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
    fn refresh_detail(&mut self) {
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
    fn sync_preview_scale(&mut self, window: &Window, cx: &mut Context<Self>) {
        let scale = preview_scale_for(window);
        if (self.preview_scale - scale).abs() < 0.01 {
            return;
        }
        self.preview_scale = scale;
        if self.active_document().is_some() {
            self.render_current_page(cx);
        }
    }

    fn reveal_crop_page(&mut self, document_id: u64, page: usize, cx: &mut Context<Self>) {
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
        self.mark_dirty(cx);
    }

    // ---------------------------------------------------------------------
    // File pickers and exporting
    // ---------------------------------------------------------------------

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

    fn start_save(&mut self, cx: &mut Context<Self>) {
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

    // ---------------------------------------------------------------------
    // Buffers
    // ---------------------------------------------------------------------

    fn current_view_state(&self) -> ViewState {
        ViewState {
            buffer: self.open_buffer,
            selection: self.open_selection,
        }
    }

    fn normalize_view(&mut self) {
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

    fn push_current_view(&mut self) {
        let view = self.current_view_state();
        if self.view_history.last().copied() != Some(view) {
            self.view_history.push(view);
        }
    }

    fn view_state_valid(&self, view: ViewState) -> bool {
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

    fn go_back(&mut self, cx: &mut Context<Self>) {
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
        if let Some(id) = self.open_selection {
            self.ensure_selection_page_preview(id, cx);
            self.request_detail_image(id, cx);
        } else {
            self.selection_page_preview = None;
            self.selection_preview_generation += 1;
        }
        cx.notify();
    }

    fn open_buffer_page(&mut self, index: usize, cx: &mut Context<Self>) {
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
        self.mark_dirty(cx);
    }

    fn close_buffer_page(&mut self, cx: &mut Context<Self>) {
        self.go_back(cx);
    }

    fn open_selection_page(&mut self, id: u64, cx: &mut Context<Self>) {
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
        self.status = "Adjust the transformations for this selection.".into();
        self.ensure_selection_page_preview(id, cx);
        self.request_detail_image(id, cx);
        cx.notify();
    }

    fn close_selection_page(&mut self, cx: &mut Context<Self>) {
        self.go_back(cx);
    }

    fn buffer_crop_count(&self, index: usize) -> usize {
        self.crops
            .iter()
            .filter(|crop| crop.buffer == index)
            .count()
    }

    fn rotate_crop(&mut self, id: u64, clockwise: bool, cx: &mut Context<Self>) {
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        if clockwise {
            crop.transform.rotate_cw();
        } else {
            crop.transform.rotate_ccw();
        }
        self.rebuild_crop_thumbnail(id);
        self.refresh_detail();
        self.status = "Updated the selection transformation.".into();
        self.mark_dirty(cx);
    }

    fn begin_zoom_drag(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.zoom_drag_crop = Some(id);
        self.update_zoom_from_position(id, position, cx);
        cx.notify();
    }

    fn update_zoom_from_position(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = *self.zoom_slider_bounds.borrow() else {
            return;
        };
        let width = bounds.size.width.as_f32().max(1.0);
        let fraction = ((position.x - bounds.left()).as_f32() / width).clamp(0.0, 1.0);
        let zoom = MIN_ZOOM + fraction * (MAX_ZOOM - MIN_ZOOM);
        let zoom = (zoom * 100.0).round() / 100.0;
        let Some(index) = self.crops.iter().position(|crop| crop.id == id) else {
            return;
        };
        let base = self.crops[index].rect;
        let effective = zoomed_rect(base, zoom);
        let actual_zoom = if effective.w > 0.0 {
            ((base.w / effective.w) * 100.0).round() / 100.0
        } else {
            zoom
        };
        if (self.crops[index].transform.zoom - actual_zoom).abs() < 0.001 {
            return;
        }

        self.crops[index].transform.zoom = actual_zoom;
        let (document_id, page) = (self.crops[index].document_id, self.crops[index].page);
        let thumb_source = self.make_thumbnail_source(document_id, page, effective);
        self.crops[index].thumb_source = thumb_source;
        self.rebuild_crop_thumbnail(id);
        cx.notify();
    }

    fn finish_zoom_drag(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.zoom_drag_crop.take() else {
            return;
        };
        let zoom = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .map(|crop| crop.transform.zoom)
            .unwrap_or(1.0);
        self.finish_zone_edit(id, cx);
        self.status = format!("Selection zone set to {:.0}%.", zoom * 100.0);
        self.mark_dirty(cx);
    }

    fn finish_zone_edit(&mut self, id: u64, cx: &mut Context<Self>) {
        let has_source = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .is_some_and(|crop| crop.thumb_source.is_some());

        self.detail_cache.remove(id);
        self.detail_generation += 1;
        self.detail_loading = None;
        if has_source {
            self.rebuild_crop_thumbnail(id);
        } else {
            self.hydrate_missing_thumbnails(cx);
        }
        if let Some(thumbnail) = self.thumbnails.get(&id).cloned() {
            self.detail_placeholder = Some(thumbnail);
        }
        self.request_detail_image(id, cx);
    }

    fn begin_selection_pan(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(viewer_bounds) = *self.selection_viewer_bounds.borrow() else {
            return;
        };
        let Some(render) = self.detail_render(id) else {
            return;
        };
        let size = render.size(0);
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return;
        }
        let image_aspect = size.width.0 as f32 / size.height.0 as f32;
        let image_bounds = contained_bounds(viewer_bounds, image_aspect);
        if !image_bounds.contains(&position) {
            return;
        }
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return;
        };

        self.selection_pan = Some(SelectionPanDrag {
            crop_id: id,
            start: position,
            base: crop.rect,
            effective: crop.effective_rect(),
            image_aspect,
        });
        self.status = "Drag to move the image and change the selection zone.".into();
        cx.notify();
    }

    fn update_selection_pan(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(pan) = self.selection_pan else {
            return;
        };
        let Some(viewer_bounds) = *self.selection_viewer_bounds.borrow() else {
            return;
        };
        let image_bounds = contained_bounds(viewer_bounds, pan.image_aspect);
        let image_width = image_bounds.size.width.as_f32().max(1.0);
        let image_height = image_bounds.size.height.as_f32().max(1.0);
        let fraction_x = (position.x - pan.start.x).as_f32() / image_width;
        let fraction_y = (position.y - pan.start.y).as_f32() / image_height;
        let Some(index) = self.crops.iter().position(|crop| crop.id == pan.crop_id) else {
            return;
        };
        let turns = self.crops[index].transform.quarter_turns;
        let delta = selection_pan_delta(
            turns,
            fraction_x,
            fraction_y,
            pan.effective.w,
            pan.effective.h,
        );
        let moved_effective = moved_rect(pan.effective, delta);
        let applied = NormPoint {
            x: moved_effective.x - pan.effective.x,
            y: moved_effective.y - pan.effective.y,
        };
        let moved_base = moved_rect(pan.base, applied);
        if moved_base == self.crops[index].rect {
            return;
        }

        self.crops[index].rect = moved_base;
        let effective = self.crops[index].effective_rect();
        let thumb_source = self.make_thumbnail_source(
            self.crops[index].document_id,
            self.crops[index].page,
            effective,
        );
        self.crops[index].thumb_source = thumb_source;
        self.rebuild_crop_thumbnail(pan.crop_id);
        cx.notify();
    }

    fn finish_selection_pan(&mut self, cx: &mut Context<Self>) {
        let Some(pan) = self.selection_pan.take() else {
            return;
        };
        let Some(crop) = self.crops.iter().find(|crop| crop.id == pan.crop_id) else {
            return;
        };
        let effective = crop.effective_rect();
        let thumb_source = self.make_thumbnail_source(crop.document_id, crop.page, effective);
        if let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == pan.crop_id) {
            crop.thumb_source = thumb_source;
        }
        self.finish_zone_edit(pan.crop_id, cx);
        self.status = "Moved the selection zone.".into();
        self.mark_dirty(cx);
    }

    fn on_selection_pan_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.update_selection_pan(event.position, cx);
    }

    fn on_zoom_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.zoom_drag_crop {
            self.update_zoom_from_position(id, event.position, cx);
        }
    }

    fn begin_tilt_drag(&mut self, id: u64, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.tilt_drag_crop = Some(id);
        self.update_tilt_from_position(id, position, cx);
        cx.notify();
    }

    fn update_tilt_from_position(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(bounds) = *self.tilt_slider_bounds.borrow() else {
            return;
        };
        let width = bounds.size.width.as_f32().max(1.0);
        let fraction = ((position.x - bounds.left()).as_f32() / width).clamp(0.0, 1.0);
        let degrees = (-45.0 + fraction * 90.0).round();
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        if (crop.transform.tilt_degrees - degrees).abs() < 0.5 {
            return;
        }
        crop.transform.tilt_degrees = degrees;
        self.rebuild_crop_thumbnail(id);
        cx.notify();
    }

    fn finish_tilt_drag(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.tilt_drag_crop.take() else {
            return;
        };
        let tilt = self
            .crops
            .iter()
            .find(|crop| crop.id == id)
            .map(|crop| crop.transform.tilt_degrees)
            .unwrap_or(0.0);
        self.refresh_detail();
        self.status = format!("Selection tilt set to {tilt:+.0} degrees.");
        self.mark_dirty(cx);
    }

    fn on_tilt_drag_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tilt_drag_crop {
            self.update_tilt_from_position(id, event.position, cx);
        }
    }

    fn reset_crop_transform(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(crop) = self.crops.iter_mut().find(|crop| crop.id == id) else {
            return;
        };
        crop.transform.quarter_turns = 0;
        crop.transform.tilt_degrees = 0.0;
        self.rebuild_crop_thumbnail(id);
        self.refresh_detail();
        self.status = "Reset the selection transformations.".into();
        self.mark_dirty(cx);
    }

    fn rebuild_crop_thumbnail(&mut self, id: u64) {
        let Some((source, transform)) =
            self.crops
                .iter()
                .find(|crop| crop.id == id)
                .and_then(|crop| {
                    crop.thumb_source
                        .as_ref()
                        .map(|source| (source.clone(), crop.render_transform()))
                })
        else {
            self.thumbnails.remove(&id);
            return;
        };

        let transformed = apply_transform_with_focus(
            (*source.image).clone(),
            transform,
            source.selection_width,
            source.selection_height,
        );
        self.thumbnails.insert(id, render_image(transformed));
    }

    fn rebuild_buffer_thumbnails(&mut self, buffer_index: usize) {
        let items = self
            .crops
            .iter()
            .filter(|crop| crop.buffer == buffer_index)
            .filter_map(|crop| {
                crop.thumb_source
                    .as_ref()
                    .map(|source| (crop.id, crop.render_transform(), source.clone()))
            })
            .collect::<Vec<_>>();

        for (id, transform, source) in items {
            let transformed = apply_transform_with_focus(
                (*source.image).clone(),
                transform,
                source.selection_width,
                source.selection_height,
            );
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

        if self.context_menu.take().is_some() {
            cx.notify();
        }

        if let Some((crop_id, handle)) = self.crop_handle_at(event.position) {
            let Some(start) = self.normalised_raw(event.position) else {
                return;
            };
            let Some(original) = self
                .crops
                .iter()
                .find(|crop| crop.id == crop_id)
                .map(|crop| crop.effective_rect())
            else {
                return;
            };

            self.active_resize = Some(CropResize {
                crop_id,
                handle,
                start,
                original,
                current: original,
                out_of_bounds: false,
            });
            self.pending_drag = None;
            self.active_move = None;
            self.hover_handle = Some((crop_id, handle));
            self.hover_crop = None;
            self.status = "Drag the handle to resize the selection.".into();
            cx.notify();
            return;
        }

        if let Some(crop_id) = self.crop_at(event.position) {
            let Some(start) = self.normalised_raw(event.position) else {
                return;
            };
            let Some(original) = self
                .crops
                .iter()
                .find(|crop| crop.id == crop_id)
                .map(|crop| crop.effective_rect())
            else {
                return;
            };

            self.active_move = Some(CropMove {
                crop_id,
                start,
                original,
                current: original,
                out_of_bounds: false,
            });
            self.pending_drag = None;
            self.active_resize = None;
            self.hover_handle = None;
            self.hover_crop = Some(crop_id);
            self.status = "Drag to move the selection.".into();
            cx.notify();
            return;
        }

        let Some(position) = self.normalised_at(event.position, false) else {
            return;
        };

        self.pending_drag = Some(DragSelection {
            start: position,
            current: position,
            out_of_bounds: false,
        });
        self.active_resize = None;
        self.active_move = None;
        self.hover_handle = None;
        self.hover_crop = None;
        self.status = "Drag to size the crop, then release over the page background.".into();
        cx.notify();
    }

    fn on_page_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || self.page_preview.is_none() {
            return;
        }

        let crop_id = self.crop_at(event.position);
        self.context_menu = crop_id.map(|crop_id| CanvasContextMenu {
            crop_id,
            position: event.position,
        });
        self.pending_drag = None;
        self.active_resize = None;
        self.active_move = None;
        self.hover_handle = None;
        self.hover_crop = crop_id;
        if crop_id.is_some() {
            self.status = "Choose an action for this selection.".into();
        }
        cx.notify();
    }

    fn on_page_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut drag) = self.pending_drag {
            let outside = self.pointer_outside_page(event.position);
            let Some(mut position) = self.normalised_at(event.position, true) else {
                return;
            };
            if event.modifiers.shift {
                let (xs, ys) = self.snap_targets(None);
                let (threshold_x, threshold_y) = self.snap_thresholds();
                position = snapped_point(
                    position,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                );
            }
            drag.current = position;
            drag.out_of_bounds = outside;
            self.pending_drag = Some(drag);
            cx.notify();
            return;
        }

        if let Some(mut resize) = self.active_resize {
            // Clamp to the page so a resize can be finished by releasing over
            // the surrounding canvas, not just over the printed page itself.
            if let Some(position) = self.normalised_at(event.position, true) {
                let delta = NormPoint {
                    x: position.x - resize.start.x,
                    y: position.y - resize.start.y,
                };
                let (min_width, min_height) = self.minimum_crop_fraction();
                let rect =
                    resized_rect(resize.original, resize.handle, delta, min_width, min_height);
                resize.current = if event.modifiers.shift {
                    let (xs, ys) = self.snap_targets(Some(resize.crop_id));
                    let (threshold_x, threshold_y) = self.snap_thresholds();
                    snapped_resized_rect(
                        rect,
                        resize.handle,
                        SnapLines {
                            xs: &xs,
                            ys: &ys,
                            threshold_x,
                            threshold_y,
                        },
                        min_width,
                        min_height,
                    )
                } else {
                    rect
                };
            }
            resize.out_of_bounds = false;
            self.active_resize = Some(resize);
            cx.notify();
            return;
        }

        if let Some(mut moving) = self.active_move {
            let Some(position) = self.normalised_raw(event.position) else {
                return;
            };
            let delta = NormPoint {
                x: position.x - moving.start.x,
                y: position.y - moving.start.y,
            };
            let rect = moved_rect(moving.original, delta);
            moving.current = if event.modifiers.shift {
                let (xs, ys) = self.snap_targets(Some(moving.crop_id));
                let (threshold_x, threshold_y) = self.snap_thresholds();
                snapped_moved_rect(
                    rect,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                )
            } else {
                rect
            };
            moving.out_of_bounds = self.pointer_outside_page(event.position);
            self.active_move = Some(moving);
            cx.notify();
            return;
        }

        let hovered_handle = self.crop_handle_at(event.position);
        let hovered_crop = if hovered_handle.is_none() {
            self.crop_at(event.position)
        } else {
            None
        };
        if hovered_handle != self.hover_handle || hovered_crop != self.hover_crop {
            self.hover_handle = hovered_handle;
            self.hover_crop = hovered_crop;
            cx.notify();
        }
    }

    fn on_page_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_drag.is_some() {
            self.finish_pending_selection(event.position, event.modifiers.shift, cx);
        } else if self.active_resize.is_some() {
            self.finish_crop_resize(event.position, event.modifiers.shift, cx);
        } else if self.active_move.is_some() {
            self.finish_crop_move(event.position, event.modifiers.shift, cx);
        }
    }

    fn on_page_mouse_up_out(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Releasing over the background around the PDF still completes the
        // crop, clamping the rectangle to the page edge.
        let inside_canvas = self
            .canvas_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&event.position));
        if inside_canvas {
            if self.finish_pending_selection(event.position, event.modifiers.shift, cx) {
                return;
            }
            if self.active_resize.is_some() {
                self.finish_crop_resize(event.position, event.modifiers.shift, cx);
                return;
            }
            if self.active_move.is_some() {
                self.finish_crop_move(event.position, event.modifiers.shift, cx);
                return;
            }
        }

        let cancelled_drag = self.pending_drag.take().is_some();
        let cancelled_resize = self.active_resize.take().is_some();
        let cancelled_move = self.active_move.take().is_some();
        if cancelled_drag || cancelled_resize || cancelled_move {
            self.status = "Selection cancelled: release over the page background to finish.".into();
            cx.notify();
        }
    }

    fn finish_pending_selection(
        &mut self,
        position: Point<Pixels>,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(mut drag) = self.pending_drag.take() else {
            return false;
        };
        let Some(mut position) = self.normalised_at(position, true) else {
            return true;
        };
        if shift {
            let (xs, ys) = self.snap_targets(None);
            let (threshold_x, threshold_y) = self.snap_thresholds();
            position = snapped_point(
                position,
                SnapLines {
                    xs: &xs,
                    ys: &ys,
                    threshold_x,
                    threshold_y,
                },
            );
        }
        drag.current = position;
        self.commit_new_selection(drag, cx);
        true
    }

    fn commit_new_selection(&mut self, drag: DragSelection, cx: &mut Context<Self>) {
        let Some(document_id) = self.current_document_id else {
            return;
        };
        let rect = NormRect::from_points(drag.start, drag.current);
        let Some(preview) = self.page_preview.as_ref() else {
            return;
        };

        if rect.is_too_small(preview.bitmap.width(), preview.bitmap.height()) {
            self.status = "That crop is too small. Drag a larger rectangle.".into();
            cx.notify();
            return;
        }

        let Some(thumb_source) = self.make_thumbnail_source(document_id, self.current_page, rect)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        let id = self.next_crop_id;
        self.next_crop_id += 1;
        let buffer = 0;
        let buffer_name = self
            .buffers
            .first()
            .map(|buffer| buffer.name.clone())
            .unwrap_or_else(|| "Buffer".into());

        self.crops.push(Crop {
            id,
            document_id,
            page: self.current_page,
            rect,
            buffer,
            transform: Transform::default(),
            thumb_source: Some(thumb_source.clone()),
        });

        let thumbnail = apply_transform_with_focus(
            (*thumb_source.image).clone(),
            Transform::default(),
            thumb_source.selection_width,
            thumb_source.selection_height,
        );
        self.thumbnails.insert(id, render_image(thumbnail));

        self.status = format!(
            "Added a selection on page {} to {buffer_name}.",
            self.current_page + 1
        );
        self.mark_dirty(cx);
    }

    fn finish_crop_resize(&mut self, position: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let Some(mut resize) = self.active_resize.take() else {
            return;
        };
        // Releasing over the canvas around the page finishes the resize with
        // the rectangle clamped to the page. Only leaving the canvas cancels.
        let inside_canvas = self
            .canvas_bounds
            .borrow()
            .is_some_and(|bounds| bounds.contains(&position));
        if !inside_canvas {
            self.status = "Resize cancelled: the selection returned to its previous area.".into();
            cx.notify();
            return;
        }
        if let Some(position) = self.normalised_at(position, true) {
            let delta = NormPoint {
                x: position.x - resize.start.x,
                y: position.y - resize.start.y,
            };
            let (min_width, min_height) = self.minimum_crop_fraction();
            let rect = resized_rect(resize.original, resize.handle, delta, min_width, min_height);
            resize.current = if shift {
                let (xs, ys) = self.snap_targets(Some(resize.crop_id));
                let (threshold_x, threshold_y) = self.snap_thresholds();
                snapped_resized_rect(
                    rect,
                    resize.handle,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                    min_width,
                    min_height,
                )
            } else {
                rect
            };
            resize.out_of_bounds = false;
        }
        self.commit_crop_resize(resize, cx);
    }

    fn commit_crop_resize(&mut self, resize: CropResize, cx: &mut Context<Self>) {
        let Some(index) = self.crops.iter().position(|crop| crop.id == resize.crop_id) else {
            return;
        };
        let page = self.crops[index].page;
        let Some((width, height)) = self
            .page_preview
            .as_ref()
            .map(|preview| preview.bitmap.dimensions())
        else {
            return;
        };

        if resize.current.is_too_small(width, height) {
            self.status = "The crop would be too small. Resize it a little larger.".into();
            cx.notify();
            return;
        }

        let (document_id, page_number) = (self.crops[index].document_id, self.crops[index].page);
        let Some(thumb_source) =
            self.make_thumbnail_source(document_id, page_number, resize.current)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        self.crops[index].rect = resize.current;
        self.crops[index].transform.zoom = 1.0;
        self.crops[index].thumb_source = Some(thumb_source);
        self.detail_cache.remove(resize.crop_id);
        self.detail_generation += 1;
        self.detail_loading = None;
        self.rebuild_crop_thumbnail(resize.crop_id);
        self.status = format!("Resized the selection on page {}.", page + 1);
        self.mark_dirty(cx);
    }

    fn finish_crop_move(&mut self, position: Point<Pixels>, shift: bool, cx: &mut Context<Self>) {
        let Some(mut moving) = self.active_move.take() else {
            return;
        };
        if let Some(position) = self.normalised_raw(position) {
            let delta = NormPoint {
                x: position.x - moving.start.x,
                y: position.y - moving.start.y,
            };
            let rect = moved_rect(moving.original, delta);
            moving.current = if shift {
                let (xs, ys) = self.snap_targets(Some(moving.crop_id));
                let (threshold_x, threshold_y) = self.snap_thresholds();
                snapped_moved_rect(
                    rect,
                    SnapLines {
                        xs: &xs,
                        ys: &ys,
                        threshold_x,
                        threshold_y,
                    },
                )
            } else {
                rect
            };
        }
        self.commit_crop_move(moving, cx);
    }

    fn commit_crop_move(&mut self, moving: CropMove, cx: &mut Context<Self>) {
        let Some(index) = self.crops.iter().position(|crop| crop.id == moving.crop_id) else {
            return;
        };
        let page = self.crops[index].page;

        let (document_id, page_number) = (self.crops[index].document_id, self.crops[index].page);
        let Some(thumb_source) =
            self.make_thumbnail_source(document_id, page_number, moving.current)
        else {
            self.status = "Could not extract that region from the rendered page.".into();
            cx.notify();
            return;
        };

        self.crops[index].rect = moving.current;
        self.crops[index].transform.zoom = 1.0;
        self.crops[index].thumb_source = Some(thumb_source);
        self.detail_cache.remove(moving.crop_id);
        self.detail_generation += 1;
        self.detail_loading = None;
        self.rebuild_crop_thumbnail(moving.crop_id);
        self.status = format!("Moved the selection on page {}.", page + 1);
        self.mark_dirty(cx);
    }

    fn crop_at(&self, position: Point<Pixels>) -> Option<u64> {
        let point = self.normalised_at(position, false)?;
        let document_id = self.current_document_id?;

        innermost_crop_id(
            self.crops.iter().filter_map(|crop| {
                (crop.document_id == document_id && crop.page == self.current_page)
                    .then_some((crop.id, crop.effective_rect()))
            }),
            point,
        )
    }

    fn crop_handle_at(&self, position: Point<Pixels>) -> Option<(u64, CropHandle)> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        let document_id = self.current_document_id?;
        let x = position.x.as_f32();
        let y = position.y.as_f32();
        const HIT_RADIUS: f32 = 10.0;
        let innermost_area = self.normalised_at(position, false).and_then(|point| {
            self.crops
                .iter()
                .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
                .filter(|crop| rect_contains_point(crop.effective_rect(), point))
                .map(|crop| rect_area(crop.effective_rect()))
                .min_by(f32::total_cmp)
        });
        let mut best: Option<(u64, CropHandle, f32, f32)> = None;

        for crop in self.crops.iter().rev() {
            if crop.document_id != document_id || crop.page != self.current_page {
                continue;
            }
            let effective = crop.effective_rect();
            let crop_bounds = norm_to_bounds(image, effective);
            let area = rect_area(effective);
            // A handle from a selection that contains the innermost selection
            // must not steal the pointer from the selection under it.
            if innermost_area.is_some_and(|innermost| area > innermost) {
                continue;
            }
            for handle in CropHandle::ALL {
                let center = crop_handle_center(crop_bounds, handle);
                let dx = x - center.x.as_f32();
                let dy = y - center.y.as_f32();
                if dx.abs() > HIT_RADIUS || dy.abs() > HIT_RADIUS {
                    continue;
                }

                let distance = dx * dx + dy * dy;
                let replace = match best {
                    None => true,
                    Some((best_id, _, best_area, best_distance)) => {
                        area < best_area
                            || (area == best_area
                                && (distance < best_distance
                                    || (distance == best_distance && crop.id > best_id)))
                    }
                };
                if replace {
                    best = Some((crop.id, handle, area, distance));
                }
            }
        }
        best.map(|(id, handle, _, _)| (id, handle))
    }

    fn snap_targets(&self, exclude: Option<u64>) -> (Vec<f32>, Vec<f32>) {
        let mut xs = vec![0.0, 1.0];
        let mut ys = vec![0.0, 1.0];
        let Some(document_id) = self.current_document_id else {
            return (xs, ys);
        };

        for crop in &self.crops {
            if crop.document_id != document_id
                || crop.page != self.current_page
                || Some(crop.id) == exclude
            {
                continue;
            }
            let effective = crop.effective_rect();
            xs.push(effective.x);
            xs.push(effective.x + effective.w);
            ys.push(effective.y);
            ys.push(effective.y + effective.h);
        }
        (xs, ys)
    }

    fn snap_thresholds(&self) -> (f32, f32) {
        let Some(bounds) = *self.canvas_bounds.borrow() else {
            return (0.0, 0.0);
        };
        let Some(aspect) = self.current_page_aspect() else {
            return (0.0, 0.0);
        };
        let image = fit_bounds(bounds, aspect);
        (
            8.0 / image.size.width.as_f32().max(1.0),
            8.0 / image.size.height.as_f32().max(1.0),
        )
    }

    fn pointer_outside_page(&self, position: Point<Pixels>) -> bool {
        let Some(bounds) = *self.canvas_bounds.borrow() else {
            return true;
        };
        let Some(aspect) = self.current_page_aspect() else {
            return true;
        };
        !fit_bounds(bounds, aspect).contains(&position)
    }

    fn minimum_crop_fraction(&self) -> (f32, f32) {
        self.page_preview
            .as_ref()
            .map(|preview| {
                let width = preview.bitmap.width().max(1) as f32;
                let height = preview.bitmap.height().max(1) as f32;
                (8.0 / width, 8.0 / height)
            })
            .unwrap_or((0.005, 0.005))
    }

    fn page_cursor(&self) -> CursorStyle {
        if self.active_move.is_some() {
            CursorStyle::ClosedHand
        } else if let Some(resize) = self.active_resize {
            resize.handle.cursor()
        } else if let Some((_, handle)) = self.hover_handle {
            handle.cursor()
        } else if self.hover_crop.is_some() {
            CursorStyle::OpenHand
        } else {
            CursorStyle::Crosshair
        }
    }

    fn normalised_raw(&self, position: Point<Pixels>) -> Option<NormPoint> {
        let bounds = (*self.canvas_bounds.borrow())?;
        let aspect = self.current_page_aspect()?;
        let image = fit_bounds(bounds, aspect);
        Some(NormPoint {
            x: (position.x - image.left()) / image.size.width,
            y: (position.y - image.top()) / image.size.height,
        })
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
        if let Some((width, height)) = self
            .active_document()
            .and_then(|document| document.page_sizes.get(self.current_page))
            && *width > 0.0
            && *height > 0.0
        {
            return Some(width / height);
        }

        self.page_preview
            .as_ref()
            .map(|preview| preview.bitmap.width() as f32 / preview.bitmap.height().max(1) as f32)
    }

    fn make_thumbnail_source(
        &self,
        document_id: u64,
        page: usize,
        rect: NormRect,
    ) -> Option<ThumbSource> {
        let image = if self.current_document_id == Some(document_id) && self.current_page == page {
            self.page_preview.as_ref().map(|preview| &preview.bitmap)
        } else {
            None
        }
        .or_else(|| {
            self.selection_page_preview
                .as_ref()
                .filter(|preview| preview.document_id == document_id && preview.page == page)
                .map(|preview| &preview.bitmap)
        })?;
        thumbnail_source_from_image(image, rect)
    }

    fn start_sidebar_resize(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_resize_start = Some((event.position.x.as_f32(), self.sidebar_width));
        self.status = "Drag to resize the sidebar.".into();
        cx.notify();
    }

    fn on_sidebar_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((start_x, start_width)) = self.sidebar_resize_start else {
            return;
        };
        let viewport_width = window.viewport_size().width.as_f32();
        let max_width =
            (viewport_width - MIN_MAIN_WIDTH).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        let width =
            (start_width + event.position.x.as_f32() - start_x).clamp(MIN_SIDEBAR_WIDTH, max_width);
        if (self.sidebar_width - width).abs() > 0.1 {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    fn finish_sidebar_resize(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_resize_start.take().is_some() {
            self.status = format!("Sidebar width: {:.0} px.", self.sidebar_width);
            cx.notify();
        }
    }

    fn accordion_height(&self, kind: AccordionKind) -> f32 {
        self.accordion_heights[kind.index()]
    }

    fn start_accordion_resize(
        &mut self,
        kind: AccordionKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.accordion_resize = Some(AccordionResize {
            kind,
            start_y: position.y.as_f32(),
            start_height: self.accordion_height(kind),
        });
        cx.notify();
    }

    fn on_accordion_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = self.accordion_resize else {
            return;
        };
        let height = (resize.start_height + event.position.y.as_f32() - resize.start_y)
            .clamp(MIN_ACCORDION_HEIGHT, MAX_ACCORDION_HEIGHT);
        if (self.accordion_height(resize.kind) - height).abs() > 0.1 {
            self.accordion_heights[resize.kind.index()] = height;
            cx.notify();
        }
    }

    fn finish_accordion_resize(&mut self, cx: &mut Context<Self>) {
        if self.accordion_resize.take().is_some() {
            cx.notify();
        }
    }

    fn render_accordion_resizer(
        &self,
        kind: AccordionKind,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("accordion-resize", kind.index()))
            .h(px(8.0))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor(CursorStyle::ResizeUpDown)
            .hover(move |style| style.bg(theme.accent.opacity(0.35)))
            .child(div().h(px(1.0)).w(px(40.0)).rounded_full().bg(theme.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.start_accordion_resize(kind, event.position, cx)
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
            )
    }

    fn remove_crop(&mut self, id: u64, cx: &mut Context<Self>) {
        self.crops.retain(|crop| crop.id != id);
        self.thumbnails.remove(&id);
        self.detail_cache.remove(id);
        if self.open_selection == Some(id) {
            self.detail_placeholder = None;
            self.go_back(cx);
        }
        self.status = "Removed the selection.".into();
        self.mark_dirty(cx);
    }

    // ---------------------------------------------------------------------
    // UI
    // ---------------------------------------------------------------------

    fn render_client_titlebar(&self, window: &Window, theme: &Theme) -> Div {
        let controls = window.window_controls();
        let active = window.is_window_active();
        let maximized = matches!(
            window.window_decorations(),
            Decorations::Client { tiling } if tiling.is_tiled()
        );
        let title_color = if active { theme.text } else { theme.muted };

        let mut drag_area = div()
            .id("titlebar-drag")
            .flex()
            .items_center()
            .gap_2()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            });
        if controls.window_menu {
            drag_area = drag_area.on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            });
        }
        drag_area = drag_area
            .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(theme.accent))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title_color)
                    .truncate()
                    .child(self.window_title()),
            );

        let mut window_buttons = Vec::new();
        if controls.minimize {
            window_buttons.push(
                window_control_button("window-minimize", "−", false, theme)
                    .on_click(|_, window, _| window.minimize_window())
                    .into_any_element(),
            );
        }
        if controls.maximize {
            let label = if maximized { "❐" } else { "□" };
            window_buttons.push(
                window_control_button("window-maximize", label, false, theme)
                    .on_click(|_, window, _| window.zoom_window())
                    .into_any_element(),
            );
        }
        window_buttons.push(
            window_control_button("window-close", "×", true, theme)
                .on_click(|_, _, cx| cx.quit())
                .into_any_element(),
        );

        div()
            .h(px(36.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(if active {
                theme.panel_bg
            } else {
                theme.sidebar_bg
            })
            .border_b_1()
            .border_color(theme.border)
            .child(drag_area)
            .children(window_buttons)
    }

    fn render_sidebar(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let content = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .text_color(theme.text)
            .child(self.render_project_output_accordion(theme, cx))
            .child(self.render_pdfs_accordion(theme, window, cx))
            .child(self.render_buffer_selections_accordion(theme, cx));

        div()
            .h_full()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .relative()
            .flex()
            .flex_col()
            .bg(theme.sidebar_bg)
            .border_r_1()
            .border_color(theme.border)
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
                            .text_color(theme.text)
                            .child("CropScan"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted)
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
                    .border_color(theme.border)
                    .bg(theme.panel_bg)
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.busy { theme.accent } else { theme.muted })
                            .child(self.status.clone()),
                    ),
            )
            .child(
                div()
                    .id("sidebar-resize-handle")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(6.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(move |style| style.bg(theme.accent.opacity(0.35)))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::start_sidebar_resize))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    ),
            )
    }

    fn render_project_output_accordion(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let project_name = self
            .project_dir
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("Unsaved project")
            .to_string();
        let project_hint = self
            .project_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Save the project to keep its PDFs and selections.".into());
        let dirty_label = if self.project_dir.is_none() {
            if self.documents.is_empty() {
                "No folder"
            } else {
                "Not saved"
            }
        } else if self.dirty {
            "Unsaved changes"
        } else {
            "Saved"
        };
        let output_text = self
            .save_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "No output folder selected yet.".into());

        let header = accordion_header(
            "toggle-project-output",
            "PROJECT & OUTPUT",
            self.project_output_expanded,
            theme,
            None,
            cx.listener(|this, _, _, cx| {
                this.project_output_expanded = !this.project_output_expanded;
                cx.notify();
            }),
        );

        let mut section = div().flex().flex_col().gap_2().child(header);
        if self.project_output_expanded {
            section = section.child(
                div()
                    .id("project-output-scroll")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel_bg)
                    .max_h(px(self.accordion_height(AccordionKind::ProjectOutput)))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .min_w_0()
                                            .truncate()
                                            .child(project_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted)
                                            .whitespace_nowrap()
                                            .child(dirty_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(project_hint),
                            )
                            .child(
                                div()
                                    .flex()
                                    .gap_2()
                                    .child(
                                        action_button("Save", !self.busy, theme)
                                            .id("save-project")
                                            .when(!self.busy, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.save_project(cx)
                                                }))
                                            }),
                                    )
                                    .child(
                                        action_button("Save as...", !self.busy, theme)
                                            .id("save-project-as")
                                            .when(!self.busy, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_save_project_as(cx)
                                                }))
                                            }),
                                    )
                                    .child(
                                        action_button("Open...", !self.busy, theme)
                                            .id("open-project")
                                            .when(!self.busy, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_open_project(cx)
                                                }))
                                            }),
                                    ),
                            ),
                    )
                    .child(div().h(px(1.0)).w_full().bg(theme.border))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(section_label("OUTPUT FOLDER", theme))
                                    .child(
                                        action_button(
                                            "Open folder",
                                            self.save_dir.is_some(),
                                            theme,
                                        )
                                        .id("open-output-dir")
                                        .when(
                                            self.save_dir.is_some(),
                                            |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(dir) = &this.save_dir {
                                                        let _ = std::fs::create_dir_all(dir);
                                                        cx.reveal_path(dir);
                                                    }
                                                }))
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(output_text),
                            )
                            .child(
                                action_button("Choose folder...", !self.busy, theme)
                                    .id("choose-output-dir")
                                    .when(!self.busy, |button| {
                                        button.on_click(
                                            cx.listener(|this, _, _, cx| this.pick_save_dir(cx)),
                                        )
                                    }),
                            ),
                    ),
            );
            section = section.child(self.render_accordion_resizer(
                AccordionKind::ProjectOutput,
                theme,
                cx,
            ));
        }
        section
    }

    fn render_pdfs_accordion(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> Div {
        let import = action_button("Import...", !self.busy, theme)
            .id("import-pdf")
            .when(!self.busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.pick_pdfs(cx)))
            })
            .into_any_element();
        let header = accordion_header(
            "toggle-pdf-files",
            "PDF FILES",
            self.pdf_files_expanded,
            theme,
            Some(import),
            cx.listener(|this, _, _, cx| {
                this.pdf_files_expanded = !this.pdf_files_expanded;
                cx.notify();
            }),
        );

        let section = div().flex().flex_col().gap_2().child(header);
        if !self.pdf_files_expanded {
            return section;
        }

        let max_page_digits = self
            .documents
            .iter()
            .map(|document| document.page_sizes.len().max(1).to_string().len())
            .max()
            .unwrap_or(1);
        let page_font_size = window.rem_size() * 0.75;
        let page_font_id = window.text_system().resolve_font(&gpui::Font::default());
        let number_width = window
            .text_system()
            .ch_advance(page_font_id, page_font_size)
            .unwrap_or(px(7.0))
            * max_page_digits as f32;

        let mut document_rows = Vec::new();
        for (index, document) in self.documents.iter().enumerate() {
            let document_id = document.id;
            let selected = self.current_document_id == Some(document_id);
            let color = buffer_color(index);
            let page_count = document.page_sizes.len().max(1);
            let current_page = self.document_page(document_id).min(page_count - 1);
            let name = document.name.clone();
            let can_previous = current_page > 0;
            let can_next = current_page + 1 < page_count;
            let show_nav = selected || self.hovered_document == Some(document_id);

            let previous =
                icon_button("<", can_previous, theme).id(("previous-document-page", document_id));
            let previous = if can_previous {
                previous.on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_document_page(document_id, current_page - 1, cx)
                }))
            } else {
                previous
            };

            let next = icon_button(">", can_next, theme).id(("next-document-page", document_id));
            let next = if can_next {
                next.on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_document_page(document_id, current_page + 1, cx)
                }))
            } else {
                next
            };

            let remove = icon_button("x", !self.busy, theme).id(("remove-document", document_id));
            let remove = if self.busy {
                remove
            } else {
                remove.on_click(
                    cx.listener(move |this, _, _, cx| this.remove_document(document_id, cx)),
                )
            };

            let row =
                div()
                    .id(("document-row", document_id))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        color.opacity(0.8)
                    } else {
                        theme.border
                    })
                    .bg(if selected {
                        color.opacity(0.08)
                    } else {
                        theme.subtle_bg
                    })
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        let next = if *hovered {
                            Some(document_id)
                        } else if this.hovered_document == Some(document_id) {
                            None
                        } else {
                            this.hovered_document
                        };
                        if next != this.hovered_document {
                            this.hovered_document = next;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .id(("select-document", document_id))
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_document(document_id, cx)
                            }))
                            .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(color))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            ),
                    )
                    .when(show_nav, |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(previous)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .child(
                                            div()
                                                .w(number_width)
                                                .text_right()
                                                .text_color(theme.text)
                                                .child(format!("{}", current_page + 1)),
                                        )
                                        .child(div().text_color(theme.muted).child("/"))
                                        .child(
                                            div()
                                                .w(number_width)
                                                .text_right()
                                                .text_color(theme.muted)
                                                .child(format!("{page_count}")),
                                        ),
                                )
                                .child(next),
                        )
                    })
                    .when(selected, |row| row.child(remove))
                    .into_any_element();
            document_rows.push(row);
        }

        let body = div()
            .id("pdf-files-scroll")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(self.accordion_height(AccordionKind::PdfFiles)))
            .overflow_y_scroll()
            .pr_1();
        let body = if document_rows.is_empty() {
            body.child(empty_panel("No PDFs imported yet.", theme))
        } else {
            body.children(document_rows)
        };
        section
            .child(body)
            .child(self.render_accordion_resizer(AccordionKind::PdfFiles, theme, cx))
    }

    fn render_buffer_selections_accordion(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let open = action_button("Open", !self.busy, theme)
            .id("open-buffer")
            .when(!self.busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.open_buffer_page(0, cx)))
            })
            .into_any_element();
        let header = accordion_header(
            "toggle-buffer-selections",
            "BUFFER SELECTIONS",
            self.buffer_selections_expanded,
            theme,
            Some(open),
            cx.listener(|this, _, _, cx| {
                this.buffer_selections_expanded = !this.buffer_selections_expanded;
                cx.notify();
            }),
        );

        let mut section = div().flex().flex_col().gap_2().child(header);
        if !self.buffer_selections_expanded {
            return section;
        }

        let selection_count = self.crops.len();
        let selection_tiles = self
            .crops
            .iter()
            .map(|crop| {
                let id = crop.id;
                let viewing = self.open_selection == Some(id);
                let thumbnail: AnyElement = match self.thumbnails.get(&id).cloned() {
                    Some(thumb) => img(ImageSource::Render(thumb))
                        .w(px(76.0))
                        .h(px(76.0))
                        .object_fit(ObjectFit::Contain)
                        .rounded_md()
                        .into_any_element(),
                    None => div()
                        .w(px(76.0))
                        .h(px(76.0))
                        .rounded_md()
                        .bg(theme.subtle_bg)
                        .into_any_element(),
                };

                div()
                    .id(("sidebar-selection", id))
                    .w(px(88.0))
                    .h(px(88.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(theme.subtle_bg)
                    .border_2()
                    .border_color(if viewing { theme.accent } else { theme.border })
                    .cursor_pointer()
                    .hover(move |style| style.border_color(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_selection_page(id, cx)))
                    .child(thumbnail)
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let selections: AnyElement = if selection_count == 0 {
            empty_panel(
                "Drag a rectangle on the page to add a crop to this buffer.",
                theme,
            )
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .w_full()
                .children(selection_tiles)
                .into_any_element()
        };

        section = section.child(
            div()
                .id("buffer-accordion-scroll")
                .flex()
                .flex_col()
                .gap_3()
                .max_h(px(self.accordion_height(AccordionKind::BufferSelections)))
                .overflow_y_scroll()
                .pr_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(section_label("SELECTIONS IN BUFFER", theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted)
                                .child(format!("{selection_count}")),
                        ),
                )
                .child(selections),
        );
        section.child(self.render_accordion_resizer(AccordionKind::BufferSelections, theme, cx))
    }

    fn render_save_button(&self, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let can_save = !self.busy && !self.crops.is_empty() && self.save_dir.is_some();
        let save_label = if self.busy {
            "Saving...".to_string()
        } else {
            format!("Save images ({})", self.crops.len())
        };
        action_button(save_label, can_save, theme)
            .id("save-all")
            .bg(if can_save {
                theme.accent
            } else {
                theme.disabled_bg
            })
            .border_color(if can_save { theme.accent } else { theme.border })
            .text_color(if can_save { gpui::white() } else { theme.muted })
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.start_save(cx)))
            })
    }

    fn render_buffer_page(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(buffer) = self.buffers.get(index) else {
            return div();
        };
        let buffer_name = buffer.name.clone();
        let count = self.buffer_crop_count(index);

        let tiles = self
            .crops
            .iter()
            .filter(|crop| crop.buffer == index)
            .map(|crop| {
                let id = crop.id;
                let viewing = self.open_selection == Some(id);
                let thumbnail: AnyElement = match self.thumbnails.get(&id).cloned() {
                    Some(thumb) => img(ImageSource::Render(thumb))
                        .w(px(204.0))
                        .h(px(164.0))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .w(px(204.0))
                        .h(px(164.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.muted)
                        .child("Rendering thumbnail...")
                        .into_any_element(),
                };

                div()
                    .id(("buffer-tile", id))
                    .w(px(220.0))
                    .h(px(180.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(theme.subtle_bg)
                    .border_2()
                    .border_color(if viewing { theme.accent } else { theme.border })
                    .cursor_pointer()
                    .hover(move |style| style.border_color(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_selection_page(id, cx)))
                    .child(thumbnail)
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let content: AnyElement = if tiles.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .text_color(theme.muted)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No selections in this buffer yet"),
                )
                .child(
                    div()
                        .text_xs()
                        .child("Draw a rectangle on a PDF page to add one."),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(tiles)
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(theme.panel_bg)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text)
                    .child(
                        action_button("← Back", true, theme)
                            .id("close-buffer-page")
                            .on_click(cx.listener(|this, _, _, cx| this.close_buffer_page(cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(buffer_color(index)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .min_w_0()
                                    .truncate()
                                    .child(buffer_name),
                            ),
                    )
                    .child(div().text_xs().text_color(theme.muted).child(format!(
                        "{} selection{}",
                        count,
                        if count == 1 { "" } else { "s" }
                    )))
                    .child(div().flex_1())
                    .child(self.render_save_button(theme, cx)),
            )
            .child(
                div().flex_1().min_h_0().p_4().child(
                    div()
                        .id(("buffer-page-scroll", index))
                        .size_full()
                        .overflow_y_scroll()
                        .child(content),
                ),
            )
    }

    fn render_selection_page(&self, id: u64, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return div();
        };
        let page = crop.page;
        let document_id = crop.document_id;
        let transform = crop.transform;
        let document_name = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
            .map(|document| document.name.clone())
            .unwrap_or_else(|| "Missing PDF".into());
        // The selection page shows the same pixels the exporter writes: a fresh
        // 300 DPI render of this selection rather than the grid thumbnail.
        let thumbnail: AnyElement = match self.detail_render(id) {
            Some(render) => img(ImageSource::Render(render))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme.muted)
                .child("Rendering the selection at 300 DPI...")
                .into_any_element(),
        };

        let zoom_fraction = ((transform.zoom - MIN_ZOOM) / (MAX_ZOOM - MIN_ZOOM)).clamp(0.0, 1.0);
        let tilt_fraction = ((transform.tilt_degrees + 45.0) / 90.0).clamp(0.0, 1.0);
        let zoom_slider = slider_track(self.zoom_slider_bounds.clone(), zoom_fraction, *theme);
        let tilt_slider = slider_track(self.tilt_slider_bounds.clone(), tilt_fraction, *theme);

        let zone_card = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_color(theme.text)
            .child(section_label("ZONE", theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(72.0))
                            .text_xs()
                            .text_color(theme.muted)
                            .child("Zoom"),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{:.0}%", transform.zoom * 100.0)),
                    )
                    .child(
                        div()
                            .id(("zoom-slider", id))
                            .flex_1()
                            .h(px(28.0))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.begin_zoom_drag(id, event.position, cx)
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                            )
                            .child(zoom_slider),
                    ),
            );

        let viewer_bounds = self.selection_viewer_bounds.clone();
        let viewer_cursor = if self.selection_pan.is_some() {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        };

        let transformations_card =
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.panel_bg)
                .text_color(theme.text)
                .child(section_label("TRANSFORMATIONS", theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(72.0))
                                .text_xs()
                                .text_color(theme.muted)
                                .child("Rotation"),
                        )
                        .child(
                            action_button("-90", !self.busy, theme)
                                .id(("selection-rotate-ccw", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.rotate_crop(id, false, cx)
                                    }))
                                }),
                        )
                        .child(
                            action_button("+90", !self.busy, theme)
                                .id(("selection-rotate-cw", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.rotate_crop(id, true, cx)
                                    }))
                                }),
                        )
                        .child(div().flex_1())
                        .child(
                            action_button("Reset", !self.busy, theme)
                                .id(("selection-reset", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.reset_crop_transform(id, cx)
                                    }))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(72.0))
                                .text_xs()
                                .text_color(theme.muted)
                                .child("Tilt"),
                        )
                        .child(
                            div()
                                .w(px(64.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{:+.0} deg", transform.tilt_degrees)),
                        )
                        .child(
                            div()
                                .id(("tilt-slider", id))
                                .flex_1()
                                .h(px(28.0))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        this.begin_tilt_drag(id, event.position, cx)
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                                )
                                .child(tilt_slider),
                        ),
                );

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(theme.panel_bg)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text)
                    .child(
                        action_button("← Back", true, theme)
                            .id("close-selection-page")
                            .on_click(cx.listener(|this, _, _, cx| this.close_selection_page(cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(document_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .child(format!("Page {}", page + 1)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        action_button("Show page", !self.busy, theme)
                            .id("selection-show-page")
                            .when(!self.busy, |button| {
                                button.on_click(cx.listener(move |this, _, _, cx| {
                                    this.reveal_crop_page(document_id, page, cx)
                                }))
                            }),
                    )
                    .child(
                        action_button("Remove", !self.busy, theme)
                            .id("selection-remove")
                            .when(!self.busy, |button| {
                                button.on_click(
                                    cx.listener(move |this, _, _, cx| this.remove_crop(id, cx)),
                                )
                            }),
                    )
                    .child(self.render_save_button(theme, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded_md()
                            .bg(theme.subtle_bg)
                            .cursor(viewer_cursor)
                            .on_children_prepainted(move |bounds, _, _| {
                                if let Some(bounds) = bounds.first() {
                                    *viewer_bounds.borrow_mut() = Some(*bounds);
                                }
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.begin_selection_pan(id, event.position, cx)
                                }),
                            )
                            .on_mouse_move(cx.listener(Self::on_selection_pan_move))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                            )
                            .child(div().absolute().inset_0())
                            .child(thumbnail),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(zone_card)
                            .child(transformations_card),
                    ),
            )
    }

    fn render_main(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        if let Some(id) = self
            .open_selection
            .filter(|id| self.crops.iter().any(|crop| crop.id == *id))
        {
            return self.render_selection_page(id, theme, cx);
        }
        if let Some(index) = self.open_buffer.filter(|index| *index < self.buffers.len()) {
            return self.render_buffer_page(index, theme, cx);
        }
        if self.active_page_count().is_none() {
            return self.render_main_without_pages(theme, cx);
        }
        let document_name = self
            .active_document()
            .map(|document| document.name.clone())
            .unwrap_or_else(|| "PDF".to_string());

        let save = self.render_save_button(theme, cx);
        let back = (!self.view_history.is_empty()).then(|| {
            action_button("← Back", true, theme)
                .id("main-view-back")
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                .into_any_element()
        });

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(theme.panel_bg)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text)
                    .children(back)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .truncate()
                            .child(document_name),
                    )
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(theme.muted).child(
                        "Drag to crop, drag handles to resize, drag inside to move. Shift snaps to edges.",
                    ))
                    .child(save),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_viewer(theme, cx)),
            )
    }

    fn render_main_without_pages(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let save = self.render_save_button(theme, cx);
        let back = (!self.view_history.is_empty()).then(|| {
            action_button("← Back", true, theme)
                .id("main-view-back")
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                .into_any_element()
        });

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(theme.panel_bg)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text)
                    .children(back)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("No PDF open"),
                    )
                    .child(div().flex_1())
                    .child(save),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_viewer(theme, cx)),
            )
    }

    fn render_viewer(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.active_document().is_none() {
            let title = if self.project_dir.is_some() {
                "Import a scanned PDF to begin"
            } else {
                "Open a project or import scanned PDFs"
            };
            let subtitle = if self.project_dir.is_some() {
                "Every PDF you import is stored inside this project folder."
            } else {
                "Projects keep your imported PDFs, crops, and selection transformations together."
            };

            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(theme.viewer_text)
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.viewer_muted)
                        .child(subtitle),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            action_button("Import PDF...", !self.busy, theme)
                                .id("welcome-import-pdf")
                                .when(!self.busy, |button| {
                                    button
                                        .on_click(cx.listener(|this, _, _, cx| this.pick_pdfs(cx)))
                                }),
                        )
                        .child(
                            action_button("Open project...", !self.busy, theme)
                                .id("welcome-open-project")
                                .when(!self.busy, |button| {
                                    button.on_click(
                                        cx.listener(|this, _, _, cx| this.pick_open_project(cx)),
                                    )
                                }),
                        ),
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
                .text_color(theme.viewer_text)
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Could not render this page"),
                )
                .child(div().text_sm().text_color(theme.error).child(error.clone()))
                .into_any_element();
        }

        if self.page_loading || self.page_preview.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.viewer_muted)
                .child(format!("Rendering page {}...", self.current_page + 1))
                .into_any_element();
        }

        self.page_canvas(theme, cx)
    }

    fn render_canvas_context_menu(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.context_menu?;
        let crop = self.crops.iter().find(|crop| crop.id == menu.crop_id)?;
        let crop_id = crop.id;
        let buffer_index = crop.buffer;
        let buffer_name = self
            .buffers
            .get(buffer_index)
            .map(|buffer| buffer.name.clone())
            .unwrap_or_else(|| "Buffer".into());
        let page = crop.page + 1;

        const MENU_WIDTH: f32 = 240.0;
        const MENU_HEIGHT: f32 = 116.0;
        const MARGIN: f32 = 8.0;
        let viewport = window.viewport_size();
        let x = menu
            .position
            .x
            .min(viewport.width - px(MENU_WIDTH + MARGIN))
            .max(px(MARGIN));
        let y = menu
            .position
            .y
            .min(viewport.height - px(MENU_HEIGHT + MARGIN))
            .max(px(MARGIN));

        let dismiss_left = cx.listener(|this, _, _, cx| {
            if this.context_menu.take().is_some() {
                cx.notify();
            }
        });
        let reopen_right = cx.listener(Self::on_page_right_mouse_down);
        let navigate = action_button("Navigate to selection", true, theme)
            .id("context-navigate-selection")
            .w_full()
            .justify_start()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.open_selection_page(crop_id, cx);
            }));
        let delete = action_button("Delete selection", true, theme)
            .id("context-delete-selection")
            .w_full()
            .justify_start()
            .text_color(theme.error)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.remove_crop(crop_id, cx);
            }));

        let menu_element = div()
            .id("canvas-context-menu")
            .absolute()
            .left(x)
            .top(y)
            .w(px(MENU_WIDTH))
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_color(theme.text)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(buffer_color(buffer_index)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted)
                            .child(format!("{buffer_name} · Page {page}")),
                    ),
            )
            .child(div().h(px(1.0)).bg(theme.border))
            .child(navigate)
            .child(delete);

        Some(
            div()
                .id("canvas-context-menu-overlay")
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("canvas-context-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, dismiss_left)
                        .on_mouse_down(MouseButton::Right, reopen_right),
                )
                .child(menu_element)
                .into_any_element(),
        )
    }

    fn page_canvas(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = self.page_preview.as_ref() else {
            return div().into_any_element();
        };
        let Some(document_id) = self.current_document_id else {
            return div().into_any_element();
        };

        let aspect = self.current_page_aspect().unwrap_or(1.0);
        let page_render = preview.render.clone();
        let active_resize = self.active_resize;
        let active_move = self.active_move;
        let resize_too_small = active_resize
            .map(|resize| {
                resize
                    .current
                    .is_too_small(preview.bitmap.width(), preview.bitmap.height())
            })
            .unwrap_or(false);
        let highlighted_crop = self
            .context_menu
            .map(|menu| menu.crop_id)
            .or_else(|| self.hover_handle.map(|(id, _)| id))
            .or(self.hover_crop);
        let hover_color = theme.accent;
        let crops = self
            .crops
            .iter()
            .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
            .map(|crop| {
                let highlighted = Some(crop.id) == highlighted_crop;
                if let Some(moving) = active_move.filter(|moving| moving.crop_id == crop.id) {
                    (
                        moving.current,
                        crop.buffer,
                        moving.out_of_bounds,
                        false,
                        highlighted,
                    )
                } else if let Some(resize) =
                    active_resize.filter(|resize| resize.crop_id == crop.id)
                {
                    (
                        resize.current,
                        crop.buffer,
                        resize.out_of_bounds,
                        resize_too_small,
                        highlighted,
                    )
                } else {
                    (
                        crop.effective_rect(),
                        crop.buffer,
                        false,
                        false,
                        highlighted,
                    )
                }
            })
            .collect::<Vec<_>>();

        let drag_rect = self.pending_drag.map(|drag| {
            (
                NormRect::from_points(drag.start, drag.current),
                drag.out_of_bounds,
            )
        });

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

                for (rect, buffer_index, out_of_bounds, invalid, highlighted) in &crops {
                    let crop_bounds = norm_to_bounds(image_bounds, *rect);
                    let color = if *out_of_bounds {
                        color(0x9ca3af)
                    } else if *invalid {
                        color(0xef4444)
                    } else if *highlighted {
                        hover_color
                    } else {
                        buffer_color(*buffer_index)
                    };
                    let fill_opacity = if *out_of_bounds {
                        0.32
                    } else if *highlighted {
                        0.2
                    } else {
                        0.12
                    };
                    window.paint_quad(fill(crop_bounds, color.opacity(fill_opacity)));
                    window.paint_quad(outline(crop_bounds, color, BorderStyle::Solid));
                    if *highlighted {
                        window.paint_quad(outline(
                            crop_bounds.inset(px(1.0)),
                            hover_color,
                            BorderStyle::Solid,
                        ));
                    }
                    paint_crop_handles(window, crop_bounds, color);
                }

                if let Some((rect, out_of_bounds)) = drag_rect {
                    let crop_bounds = norm_to_bounds(image_bounds, rect);
                    let color = if out_of_bounds {
                        color(0x9ca3af)
                    } else {
                        color(0x60a5fa)
                    };
                    let fill_opacity = if out_of_bounds { 0.32 } else { 0.22 };
                    window.paint_quad(fill(crop_bounds, color.opacity(fill_opacity)));
                    window.paint_quad(outline(crop_bounds, color, BorderStyle::Solid));
                }
            },
        )
        .size_full();

        div()
            .size_full()
            .relative()
            .cursor(self.page_cursor())
            .child(canvas_element)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_page_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::on_page_right_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::on_page_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_page_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_page_mouse_up_out))
            .into_any_element()
    }
}

impl Render for CropScanApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.normalize_view();
        self.sync_preview_scale(window, cx);
        let theme = Theme::from_appearance(window.appearance());
        let title = self.window_title();
        if self.last_title.as_deref() != Some(title.as_str()) {
            window.set_window_title(&title);
            self.last_title = Some(title);
        }

        let sidebar = self.render_sidebar(&theme, window, cx);
        let main = self.render_main(&theme, cx);
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(sidebar)
            .child(main);

        let root: AnyElement = match window.window_decorations() {
            Decorations::Server => div()
                .size_full()
                .flex()
                .flex_row()
                .bg(theme.page_bg)
                .child(body)
                .into_any_element(),
            Decorations::Client { .. } => {
                let titlebar = self.render_client_titlebar(window, &theme);
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(theme.page_bg)
                    .child(titlebar)
                    .child(body)
                    .children(client_resize_handles())
                    .into_any_element()
            }
        };

        let overlay: Option<AnyElement> = if self.sidebar_resize_start.is_some() {
            Some(
                div()
                    .id("sidebar-resize-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_sidebar_resize_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.selection_pan.is_some() {
            Some(
                div()
                    .id("selection-pan-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ClosedHand)
                    .on_mouse_move(cx.listener(Self::on_selection_pan_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.tilt_drag_crop.is_some() {
            Some(
                div()
                    .id("tilt-drag-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_tilt_drag_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.zoom_drag_crop.is_some() {
            Some(
                div()
                    .id("zoom-drag-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_zoom_drag_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.accordion_resize.is_some() {
            Some(
                div()
                    .id("accordion-resize-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_move(cx.listener(Self::on_accordion_resize_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        let context_menu = self.render_canvas_context_menu(&theme, window, cx);
        if overlay.is_some() || context_menu.is_some() {
            let mut container = div().relative().size_full().child(root);
            if let Some(overlay) = overlay {
                container = container.child(overlay);
            }
            if let Some(context_menu) = context_menu {
                container = container.child(context_menu);
            }
            container.into_any_element()
        } else {
            root
        }
    }
}

// -------------------------------------------------------------------------
// Helpers
// -------------------------------------------------------------------------

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn default_output_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .map(|home| home.join("Pictures").join("CropScan"))
}

fn section_label(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(text)
}

fn accordion_header(
    id: &'static str,
    title: &'static str,
    expanded: bool,
    theme: &Theme,
    action: Option<AnyElement>,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .on_click(toggle)
                .child(
                    div()
                        .w(px(12.0))
                        .text_xs()
                        .text_color(theme.muted)
                        .child(if expanded { "▾" } else { "▸" }),
                )
                .child(section_label(title, theme)),
        )
        .children(action)
}

fn empty_panel(message: &'static str, theme: &Theme) -> Div {
    div()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted)
        .child(message)
}

fn crop_handle_center(bounds: Bounds<Pixels>, handle: CropHandle) -> Point<Pixels> {
    match handle {
        CropHandle::TopLeft => Point::new(bounds.left(), bounds.top()),
        CropHandle::Top => bounds.top_center(),
        CropHandle::TopRight => bounds.top_right(),
        CropHandle::Right => bounds.right_center(),
        CropHandle::BottomRight => bounds.bottom_right(),
        CropHandle::Bottom => bounds.bottom_center(),
        CropHandle::BottomLeft => bounds.bottom_left(),
        CropHandle::Left => bounds.left_center(),
    }
}

fn paint_crop_handles(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    let size = px(8.0);
    let half = px(4.0);
    for handle in CropHandle::ALL {
        let center = crop_handle_center(bounds, handle);
        let handle_bounds = Bounds::new(
            Point::new(center.x - half, center.y - half),
            gpui::size(size, size),
        );
        window.paint_quad(fill(handle_bounds, gpui::white()));
        window.paint_quad(outline(handle_bounds, color, BorderStyle::Solid));
    }
}

fn rect_area(rect: NormRect) -> f32 {
    rect.w.max(0.0) * rect.h.max(0.0)
}

fn rect_contains_point(rect: NormRect, point: NormPoint) -> bool {
    point.x >= rect.x
        && point.x <= rect.x + rect.w
        && point.y >= rect.y
        && point.y <= rect.y + rect.h
}

/// Picks the smallest rectangle containing the point, so a selection nested
/// inside another one is the one that receives hover, resize, and right-click
/// input. Ties go to the most recently created selection.
fn innermost_crop_id(
    crops: impl IntoIterator<Item = (u64, NormRect)>,
    point: NormPoint,
) -> Option<u64> {
    let mut best: Option<(u64, f32)> = None;
    for (id, rect) in crops {
        if !rect_contains_point(rect, point) {
            continue;
        }
        let area = rect_area(rect);
        let replace = match best {
            None => true,
            Some((best_id, best_area)) => area < best_area || (area == best_area && id > best_id),
        };
        if replace {
            best = Some((id, area));
        }
    }
    best.map(|(id, _)| id)
}

fn resized_rect(
    original: NormRect,
    handle: CropHandle,
    delta: NormPoint,
    min_width: f32,
    min_height: f32,
) -> NormRect {
    let mut x0 = original.x;
    let mut y0 = original.y;
    let mut x1 = original.x + original.w;
    let mut y1 = original.y + original.h;

    if handle.moves_left() {
        x0 = (x0 + delta.x).clamp(0.0, (x1 - min_width).max(0.0));
    }
    if handle.moves_right() {
        x1 = (x1 + delta.x).clamp((x0 + min_width).min(1.0), 1.0);
    }
    if handle.moves_top() {
        y0 = (y0 + delta.y).clamp(0.0, (y1 - min_height).max(0.0));
    }
    if handle.moves_bottom() {
        y1 = (y1 + delta.y).clamp((y0 + min_height).min(1.0), 1.0);
    }

    NormRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

fn moved_rect(original: NormRect, delta: NormPoint) -> NormRect {
    let max_x = (1.0 - original.w).max(0.0);
    let max_y = (1.0 - original.h).max(0.0);
    NormRect {
        x: (original.x + delta.x).clamp(0.0, max_x),
        y: (original.y + delta.y).clamp(0.0, max_y),
        w: original.w,
        h: original.h,
    }
}

fn selection_pan_delta(
    quarter_turns: u8,
    fraction_x: f32,
    fraction_y: f32,
    selection_width: f32,
    selection_height: f32,
) -> NormPoint {
    let x = fraction_x * selection_width;
    let y = fraction_y * selection_height;
    match quarter_turns % 4 {
        1 => NormPoint { x: -y, y: x },
        2 => NormPoint { x, y },
        3 => NormPoint { x: y, y: -x },
        _ => NormPoint { x: -x, y: -y },
    }
}

fn nearest_snap(value: f32, targets: &[f32], threshold: f32) -> Option<f32> {
    let mut best: Option<(f32, f32)> = None;
    for target in targets {
        let distance = (target - value).abs();
        if distance <= threshold && best.is_none_or(|(best_distance, _)| distance < best_distance) {
            best = Some((distance, *target));
        }
    }
    best.map(|(_, target)| target)
}

#[derive(Clone, Copy)]
struct SnapLines<'a> {
    xs: &'a [f32],
    ys: &'a [f32],
    threshold_x: f32,
    threshold_y: f32,
}

fn snapped_point(point: NormPoint, snap: SnapLines<'_>) -> NormPoint {
    NormPoint {
        x: nearest_snap(point.x, snap.xs, snap.threshold_x).unwrap_or(point.x),
        y: nearest_snap(point.y, snap.ys, snap.threshold_y).unwrap_or(point.y),
    }
}

fn snapped_resized_rect(
    rect: NormRect,
    handle: CropHandle,
    snap: SnapLines<'_>,
    min_width: f32,
    min_height: f32,
) -> NormRect {
    let mut x0 = rect.x;
    let mut y0 = rect.y;
    let mut x1 = rect.x + rect.w;
    let mut y1 = rect.y + rect.h;

    if handle.moves_left() {
        x0 = nearest_snap(x0, snap.xs, snap.threshold_x).unwrap_or(x0);
        x0 = x0.clamp(0.0, (x1 - min_width).max(0.0));
    }
    if handle.moves_right() {
        x1 = nearest_snap(x1, snap.xs, snap.threshold_x).unwrap_or(x1);
        x1 = x1.clamp((x0 + min_width).min(1.0), 1.0);
    }
    if handle.moves_top() {
        y0 = nearest_snap(y0, snap.ys, snap.threshold_y).unwrap_or(y0);
        y0 = y0.clamp(0.0, (y1 - min_height).max(0.0));
    }
    if handle.moves_bottom() {
        y1 = nearest_snap(y1, snap.ys, snap.threshold_y).unwrap_or(y1);
        y1 = y1.clamp((y0 + min_height).min(1.0), 1.0);
    }

    NormRect {
        x: x0,
        y: y0,
        w: (x1 - x0).max(0.0),
        h: (y1 - y0).max(0.0),
    }
}

fn snapped_moved_rect(rect: NormRect, snap: SnapLines<'_>) -> NormRect {
    let delta_x = [rect.x, rect.x + rect.w]
        .into_iter()
        .filter_map(|edge| {
            nearest_snap(edge, snap.xs, snap.threshold_x).map(|target| target - edge)
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);
    let delta_y = [rect.y, rect.y + rect.h]
        .into_iter()
        .filter_map(|edge| {
            nearest_snap(edge, snap.ys, snap.threshold_y).map(|target| target - edge)
        })
        .min_by(|a, b| a.abs().total_cmp(&b.abs()))
        .unwrap_or(0.0);

    moved_rect(
        rect,
        NormPoint {
            x: delta_x,
            y: delta_y,
        },
    )
}

fn slider_track(
    bounds_cell: Rc<RefCell<Option<Bounds<Pixels>>>>,
    fraction: f32,
    theme: Theme,
) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            *bounds_cell.borrow_mut() = Some(bounds);
        },
        move |bounds, _, window, _| {
            let center_y = bounds.center().y.as_f32();
            let track_height = 4.0;
            let track = Bounds::new(
                Point::new(bounds.left(), px(center_y - track_height / 2.0)),
                gpui::size(bounds.size.width, px(track_height)),
            );
            window.paint_quad(fill(track, theme.border));

            let fraction = fraction.clamp(0.0, 1.0);
            let filled = Bounds::new(
                track.origin,
                gpui::size(px(track.size.width.as_f32() * fraction), track.size.height),
            );
            window.paint_quad(fill(filled, theme.accent));

            let knob_size = 14.0;
            let knob_center_x = track.left().as_f32() + track.size.width.as_f32() * fraction;
            let knob = Bounds::new(
                Point::new(
                    px(knob_center_x - knob_size / 2.0),
                    px(center_y - knob_size / 2.0),
                ),
                gpui::size(px(knob_size), px(knob_size)),
            );
            window.paint_quad(fill(knob, theme.accent));
        },
    )
    .size_full()
    .into_any_element()
}

fn icon_button(label: &'static str, enabled: bool, theme: &Theme) -> Div {
    let button = div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(22.0))
        .h(px(22.0))
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel_bg)
        .text_xs()
        .line_height(px(22.0))
        .text_center()
        .text_color(theme.text)
        .child(label);

    if enabled {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
    } else {
        button.opacity(0.4)
    }
}

fn action_button(label: impl Into<SharedString>, enabled: bool, theme: &Theme) -> Div {
    let button = div()
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel_bg)
        .text_xs()
        .text_color(theme.text)
        .child(label.into());

    if enabled {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
    } else {
        button.opacity(0.4)
    }
}

fn window_control_button(
    id: &'static str,
    label: &'static str,
    close: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.0))
        .h(px(26.0))
        .rounded_md()
        .text_sm()
        .text_color(theme.muted)
        .cursor_pointer()
        .hover(move |style| {
            if close {
                style.bg(color(0xdc2626)).text_color(gpui::white())
            } else {
                style.bg(theme.hover).text_color(theme.text)
            }
        })
        .child(label)
}

fn client_resize_handles() -> Vec<AnyElement> {
    let edge = px(6.0);
    let corner = px(12.0);

    vec![
        resize_handle(
            "window-resize-top",
            ResizeEdge::Top,
            CursorStyle::ResizeUpDown,
            div().top_0().left(corner).right(corner).h(edge),
        ),
        resize_handle(
            "window-resize-bottom",
            ResizeEdge::Bottom,
            CursorStyle::ResizeUpDown,
            div().bottom_0().left(corner).right(corner).h(edge),
        ),
        resize_handle(
            "window-resize-left",
            ResizeEdge::Left,
            CursorStyle::ResizeLeftRight,
            div().left_0().top(corner).bottom(corner).w(edge),
        ),
        resize_handle(
            "window-resize-right",
            ResizeEdge::Right,
            CursorStyle::ResizeLeftRight,
            div().right_0().top(corner).bottom(corner).w(edge),
        ),
        resize_handle(
            "window-resize-top-left",
            ResizeEdge::TopLeft,
            CursorStyle::ResizeUpLeftDownRight,
            div().top_0().left_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-top-right",
            ResizeEdge::TopRight,
            CursorStyle::ResizeUpRightDownLeft,
            div().top_0().right_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-bottom-left",
            ResizeEdge::BottomLeft,
            CursorStyle::ResizeUpRightDownLeft,
            div().bottom_0().left_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-bottom-right",
            ResizeEdge::BottomRight,
            CursorStyle::ResizeUpLeftDownRight,
            div().bottom_0().right_0().w(corner).h(corner),
        ),
    ]
}

fn resize_handle(
    id: &'static str,
    edge: ResizeEdge,
    cursor: CursorStyle,
    element: Div,
) -> AnyElement {
    element
        .id(id)
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            window.start_window_resize(edge)
        })
        .into_any_element()
}

fn buffer_color(index: usize) -> Hsla {
    rgb(BUFFER_COLORS[index % BUFFER_COLORS.len()]).into()
}

/// Pixels per PDF point for page previews. The base scale keeps a page readable
/// at 1x, and multiplying by the window scale factor stops HiDPI displays from
/// stretching the preview bitmap across twice as many device pixels.
fn preview_scale_for(window: &Window) -> f32 {
    (BASE_PREVIEW_SCALE * window.scale_factor()).clamp(BASE_PREVIEW_SCALE, MAX_PREVIEW_SCALE)
}

fn fit_bounds(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
    const VIEWER_PADDING: f32 = 16.0;
    let available_width = (bounds.size.width.as_f32() - VIEWER_PADDING * 2.0).max(1.0);
    let available_height = (bounds.size.height.as_f32() - VIEWER_PADDING * 2.0).max(1.0);
    let available_aspect = available_width / available_height;

    let (width, height) = if available_aspect > aspect {
        (available_height * aspect, available_height)
    } else {
        (available_width, available_width / aspect)
    };

    Bounds::centered_at(bounds.center(), gpui::size(px(width), px(height)))
}

fn contained_bounds(bounds: Bounds<Pixels>, aspect: f32) -> Bounds<Pixels> {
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

fn thumbnail_source_from_image(image: &RgbaImage, rect: NormRect) -> Option<ThumbSource> {
    let (page_width, page_height) = image.dimensions();
    let selection = rect.pixel_rect(page_width, page_height);
    if selection.width == 0 || selection.height == 0 {
        return None;
    }

    let region = image::imageops::crop_imm(
        image,
        selection.x,
        selection.y,
        selection.width,
        selection.height,
    )
    .to_image();
    let resized = downscale_to_fit(region, THUMBNAIL_SIDE);
    if resized.width() == 0 || resized.height() == 0 {
        return None;
    }

    Some(ThumbSource {
        selection_width: resized.width(),
        selection_height: resized.height(),
        image: Arc::new(resized),
    })
}

fn save_crops(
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
            match pdf::render_page_selection(bytes, page, SAVE_SCALE, job.rect, 1.0).and_then(
                |(bitmap, selection_width, selection_height)| {
                    Ok((bitmap.to_rgba_image()?, selection_width, selection_height))
                },
            ) {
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
            let crop = image::imageops::crop_imm(
                &page_image,
                selection.x,
                selection.y,
                selection.width,
                selection.height,
            )
            .to_image();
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

fn save_crop(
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
    output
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_top_left_moves_only_its_edges() {
        let rect = resized_rect(
            NormRect {
                x: 0.2,
                y: 0.2,
                w: 0.4,
                h: 0.4,
            },
            CropHandle::TopLeft,
            NormPoint { x: -0.1, y: -0.1 },
            0.01,
            0.01,
        );
        assert!((rect.x - 0.1).abs() < 1e-6);
        assert!((rect.y - 0.1).abs() < 1e-6);
        assert!((rect.w - 0.5).abs() < 1e-6);
        assert!((rect.h - 0.5).abs() < 1e-6);
    }

    #[test]
    fn resizing_is_clamped_to_the_page_and_minimum_size() {
        let rect = resized_rect(
            NormRect {
                x: 0.1,
                y: 0.1,
                w: 0.2,
                h: 0.2,
            },
            CropHandle::BottomRight,
            NormPoint { x: 5.0, y: 5.0 },
            0.01,
            0.01,
        );
        assert!((rect.x + rect.w - 1.0).abs() < 1e-6);
        assert!((rect.y + rect.h - 1.0).abs() < 1e-6);

        let collapsed = resized_rect(
            NormRect {
                x: 0.1,
                y: 0.1,
                w: 0.2,
                h: 0.2,
            },
            CropHandle::BottomRight,
            NormPoint { x: -5.0, y: -5.0 },
            0.01,
            0.01,
        );
        assert!((collapsed.w - 0.01).abs() < 1e-6);
        assert!((collapsed.h - 0.01).abs() < 1e-6);
    }

    #[test]
    fn dragging_the_selection_image_moves_the_zone_with_rotation() {
        let unrotated = selection_pan_delta(0, 0.1, -0.2, 0.5, 0.25);
        assert!((unrotated.x + 0.05).abs() < 1e-6);
        assert!((unrotated.y - 0.05).abs() < 1e-6);

        let quarter_turned = selection_pan_delta(1, 0.1, -0.2, 0.5, 0.25);
        assert!((quarter_turned.x - 0.05).abs() < 1e-6);
        assert!((quarter_turned.y - 0.05).abs() < 1e-6);

        let half_turned = selection_pan_delta(2, 0.1, -0.2, 0.5, 0.25);
        assert!((half_turned.x - 0.05).abs() < 1e-6);
        assert!((half_turned.y + 0.05).abs() < 1e-6);
    }

    #[test]
    fn overlapping_selections_pick_the_innermost_one() {
        let outer = NormRect {
            x: 0.1,
            y: 0.1,
            w: 0.8,
            h: 0.8,
        };
        let inner = NormRect {
            x: 0.3,
            y: 0.3,
            w: 0.2,
            h: 0.2,
        };
        let point = NormPoint { x: 0.4, y: 0.4 };

        assert_eq!(innermost_crop_id([(1, outer), (2, inner)], point), Some(2));
        assert_eq!(
            innermost_crop_id([(1, outer), (2, inner)], NormPoint { x: 0.05, y: 0.05 }),
            None
        );
        assert_eq!(
            innermost_crop_id([(1, outer), (2, inner)], NormPoint { x: 0.15, y: 0.15 }),
            Some(1)
        );
    }

    #[test]
    fn equally_sized_overlaps_prefer_the_newest_selection() {
        let rect = NormRect {
            x: 0.2,
            y: 0.2,
            w: 0.4,
            h: 0.4,
        };
        let point = NormPoint { x: 0.3, y: 0.3 };

        assert_eq!(innermost_crop_id([(4, rect), (9, rect)], point), Some(9));
    }

    #[test]
    fn moving_a_rect_keeps_it_inside_the_page() {
        let rect = moved_rect(
            NormRect {
                x: 0.2,
                y: 0.3,
                w: 0.3,
                h: 0.2,
            },
            NormPoint { x: 0.1, y: 0.1 },
        );
        assert!((rect.x - 0.3).abs() < 1e-6);
        assert!((rect.y - 0.4).abs() < 1e-6);

        let clamped = moved_rect(
            NormRect {
                x: 0.2,
                y: 0.3,
                w: 0.3,
                h: 0.2,
            },
            NormPoint { x: 5.0, y: -5.0 },
        );
        assert!((clamped.x - 0.7).abs() < 1e-6);
        assert!(clamped.y.abs() < 1e-6);
        assert!((clamped.w - 0.3).abs() < 1e-6);
        assert!((clamped.h - 0.2).abs() < 1e-6);
    }

    #[test]
    fn shift_snapping_uses_nearby_edges() {
        let snap = SnapLines {
            xs: &[0.0, 0.5, 1.0],
            ys: &[0.0, 0.4, 1.0],
            threshold_x: 0.02,
            threshold_y: 0.02,
        };

        let point = snapped_point(NormPoint { x: 0.51, y: 0.39 }, snap);
        assert!((point.x - 0.5).abs() < 1e-6);
        assert!((point.y - 0.4).abs() < 1e-6);

        let resized = snapped_resized_rect(
            NormRect {
                x: 0.2,
                y: 0.2,
                w: 0.31,
                h: 0.19,
            },
            CropHandle::BottomRight,
            snap,
            0.01,
            0.01,
        );
        assert!((resized.x + resized.w - 0.5).abs() < 1e-6);
        assert!((resized.y + resized.h - 0.4).abs() < 1e-6);

        let moved = snapped_moved_rect(
            NormRect {
                x: 0.18,
                y: 0.2,
                w: 0.3,
                h: 0.2,
            },
            snap,
        );
        assert!((moved.x - 0.2).abs() < 1e-6);
    }
}
