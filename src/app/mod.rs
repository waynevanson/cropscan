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
    ObjectFit, PathBuilder, PathPromptOptions, Pixels, Point, Render, RenderImage, ResizeEdge,
    SharedString, Stateful, Subscription, Task, Window, WindowAppearance, WindowBounds, canvas,
    div, fill, img, outline, prelude::*, px, rgb,
};
use image::RgbaImage;
use smallvec::smallvec;

use crate::model::{
    BufferSection, Crop, MAX_ZOOM, MIN_ZOOM, NormPoint, NormRect, ThumbSource, Transform,
    apply_transform_with_focus, crop_region_with_white, rotated_pixel_region, zoomed_rect,
};
use crate::pdf::{self, PageBitmap};
use crate::project::{self, ProjectDocumentSnapshot, ProjectSelection, ProjectSnapshot};
use crate::window_state;

/// Page previews are rendered at this many pixels per PDF point, multiplied by
mod cache;
mod canvas_edit;
mod canvas_input;
mod canvas_math;
mod constants;
mod details;
mod documents;
mod helpers;
mod history;
mod init;
mod layout;
mod navigation;
mod pages;
mod projects;
mod save;
mod selection_view;
mod theme;
mod transform;
mod ui;

#[cfg(test)]
mod tests;

use cache::DetailCache;
use canvas_math::*;
use constants::*;
use helpers::*;
use save::*;
use theme::{Theme, color};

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
    render: Arc<RenderImage>,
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
    rotation: f32,
}

#[derive(Clone, Copy, Debug)]
struct CropRotate {
    crop_id: u64,
    start_angle: f32,
    original_degrees: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewState {
    buffer: Option<usize>,
    selection: Option<u64>,
}

/// Which selections the buffer page shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BufferScope {
    All,
    Document,
    Page,
}

impl BufferScope {
    fn next(self) -> Self {
        match self {
            Self::All => Self::Document,
            Self::Document => Self::Page,
            Self::Page => Self::All,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::All => "All PDFs",
            Self::Document => "This PDF",
            Self::Page => "This page",
        }
    }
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

#[derive(Clone, Copy, Debug)]
struct SelectionResize {
    crop_id: u64,
    handle: CropHandle,
    page_handle: CropHandle,
    start: Point<Pixels>,
    effective: NormRect,
    image_aspect: f32,
    quarter_turns: u8,
    rotation: f32,
}

#[derive(Clone)]
struct SaveJob {
    crop_id: u64,
    document_id: u64,
    document_name: String,
    page: usize,
    rect: NormRect,
    transform: Transform,
    rotation: f32,
    buffer_name: String,
}

#[derive(Default)]
struct SaveReport {
    saved: usize,
    errors: Vec<String>,
}
#[derive(Clone, Copy)]
struct SnapLines<'a> {
    xs: &'a [f32],
    ys: &'a [f32],
    threshold_x: f32,
    threshold_y: f32,
}

pub struct CropScanApp {
    project_dir: Option<PathBuf>,
    dirty: bool,
    revision: u64,
    project_generation: u64,
    undo_history: Vec<ProjectSnapshot>,
    redo_history: Vec<ProjectSnapshot>,

    documents: Vec<PdfDocument>,
    current_document_id: Option<u64>,
    next_document_id: u64,
    current_page: usize,
    /// Last viewed page for each imported PDF. The current document's page is
    /// mirrored in `current_page` while it is active.
    document_pages: HashMap<u64, usize>,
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
    active_rotate: Option<CropRotate>,
    hover_handle: Option<(u64, CropHandle)>,
    hover_rotate: Option<u64>,
    hover_crop: Option<u64>,
    context_menu: Option<CanvasContextMenu>,
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_drag_crop: Option<u64>,
    zoom_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    zoom_drag_crop: Option<u64>,
    selection_viewer_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    selection_pan: Option<SelectionPanDrag>,
    selection_resize: Option<SelectionResize>,
    selection_handle_hover: Option<CropHandle>,
    open_selection: Option<u64>,
    open_buffer: Option<usize>,
    buffer_scope: BufferScope,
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
