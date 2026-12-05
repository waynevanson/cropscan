pub(super) const BASE_PREVIEW_SCALE: f32 = 1.6;
/// Caps the preview render so one page stays inside a sane memory budget.
pub(super) const MAX_PREVIEW_SCALE: f32 = 3.2;
/// PDF points are 1/72 inch; scans in the reference set are 300 DPI.
pub(super) const SAVE_SCALE: f32 = 300.0 / 72.0;
pub(super) const THUMBNAIL_SIDE: u32 = 420;
/// PDF points per pixel scale for the page picker. Small enough to keep a
/// whole document's thumbnails in memory, large enough for a crisp sidebar tile.
pub(super) const PAGE_THUMBNAIL_SCALE: f32 = 0.3;
pub(super) const MIN_SIDEBAR_WIDTH: f32 = 260.0;
pub(super) const MAX_SIDEBAR_WIDTH: f32 = 640.0;
pub(super) const MIN_MAIN_WIDTH: f32 = 360.0;
pub(super) const MIN_ACCORDION_HEIGHT: f32 = 80.0;
pub(super) const MAX_ACCORDION_HEIGHT: f32 = 760.0;
pub(super) const MAX_UNDO_HISTORY: usize = 100;

pub(super) const BUFFER_COLORS: [u32; 8] = [
    0x2563eb, 0x059669, 0xd97706, 0xdc2626, 0x7c3aed, 0xdb2777, 0x0d9488, 0x65a30d,
];

/// Maximum zoom of the PDF viewer, expressed as the smallest visible fraction
/// of a page.
pub(super) const MIN_PAGE_VIEW_SIZE: f32 = 0.02;
/// One click of the viewer zoom buttons (or Ctrl+wheel notch).
pub(super) const PAGE_ZOOM_STEP: f32 = 1.25;
