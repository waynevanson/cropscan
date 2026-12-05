use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result, bail};
use gpui::{
    AnyElement, BorderStyle, Bounds, ClickEvent, Context, Corners, CursorStyle, Decorations, Div,
    FontWeight, Hsla, ImageSource, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PathBuilder, PathPromptOptions, PinchEvent, Pixels, Point, Render, RenderImage,
    ResizeEdge, ScrollEvent, SharedString, Stateful, Subscription, Task, Window, WindowAppearance,
    WindowBounds, canvas, div, fill, img, outline, prelude::*, px, rgb,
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
mod canvas_edit;
mod canvas_input;
mod canvas_math;
mod constants;
mod documents;
mod helpers;
mod history;
mod init;
mod layout;
mod navigation;
mod pages;
mod projects;
mod save;
mod theme;
mod transform;
mod ui;
mod view;

#[cfg(test)]
mod tests;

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

/// The page preview rotated into the orientation of the focused selection.
struct RotatedPagePreview {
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

/// A corner where the pointer sits just outside the selection, so the rotate
/// handle is shown there instead of the corner's resize node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RotateHover {
    crop_id: u64,
    corner: CropHandle,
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
    /// The part of the page shown in the PDF viewer. `None` fits the whole page.
    page_view: Option<NormRect>,
    /// Clockwise rotation applied to the PDF page in selection mode.
    page_rotation: f32,
    /// `page_preview` rotated by `page_rotation`, when selection mode is active.
    rotated_page_preview: Option<RotatedPagePreview>,

    buffers: Vec<BufferSection>,
    crops: Vec<Crop>,
    /// Low-resolution renders for the buffer grid.
    thumbnails: HashMap<u64, Arc<RenderImage>>,
    next_crop_id: u64,

    pending_drag: Option<DragSelection>,
    active_resize: Option<CropResize>,
    active_move: Option<CropMove>,
    active_rotate: Option<CropRotate>,
    hover_handle: Option<(u64, CropHandle)>,
    hover_rotate: Option<RotateHover>,
    hover_crop: Option<u64>,
    context_menu: Option<CanvasContextMenu>,
    canvas_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    tilt_drag_crop: Option<u64>,
    zoom_slider_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    zoom_drag_crop: Option<u64>,
    /// The selection the user last focused (for example from the buffer).
    open_selection: Option<u64>,
    open_buffer: Option<usize>,
    buffer_scope: BufferScope,
    project_output_expanded: bool,
    pdf_files_expanded: bool,
    buffer_selections_expanded: bool,
    sidebar_width: f32,
    sidebar_resize_start: Option<(f32, f32)>,
    accordion_heights: [f32; 3],
    accordion_resize: Option<AccordionResize>,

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
