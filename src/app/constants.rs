pub(super) const BASE_PREVIEW_SCALE: f32 = 1.6;
/// Caps the preview render so one page stays inside a sane memory budget.
pub(super) const MAX_PREVIEW_SCALE: f32 = 3.2;
/// PDF points are 1/72 inch; scans in the reference set are 300 DPI.
pub(super) const SAVE_SCALE: f32 = 300.0 / 72.0;
/// Recently viewed selections keep their 300 DPI renders around so moving
/// between them does not start the PDF renderer again.
pub(super) const DETAIL_CACHE_MAX_ENTRIES: usize = 128;
/// The cache may grow to this size, but only as far as the system's available
/// memory allows. A full-page crop at 300 DPI can be tens of megabytes.
pub(super) const DETAIL_CACHE_MAX_BUDGET: usize = 1024 * 1024 * 1024;
/// Used when the platform does not expose available memory.
pub(super) const DETAIL_CACHE_FALLBACK_BUDGET: usize = 256 * 1024 * 1024;
pub(super) const THUMBNAIL_SIDE: u32 = 420;
pub(super) const MIN_SIDEBAR_WIDTH: f32 = 260.0;
pub(super) const MAX_SIDEBAR_WIDTH: f32 = 640.0;
pub(super) const MIN_MAIN_WIDTH: f32 = 360.0;
pub(super) const MIN_ACCORDION_HEIGHT: f32 = 80.0;
pub(super) const MAX_ACCORDION_HEIGHT: f32 = 760.0;
pub(super) const MAX_UNDO_HISTORY: usize = 100;

pub(super) const BUFFER_COLORS: [u32; 8] = [
    0x2563eb, 0x059669, 0xd97706, 0xdc2626, 0x7c3aed, 0xdb2777, 0x0d9488, 0x65a30d,
];
