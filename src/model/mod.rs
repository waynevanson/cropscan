use std::sync::Arc;

use image::{Rgba, RgbaImage};
use imageproc::geometric_transformations::{Border, Interpolation, rotate_about_center, rotate90};
use serde::{Deserialize, Serialize};

/// A point in page-normalised coordinates, where `(0, 0)` is the top-left and
/// `(1, 1)` is the bottom-right of the rendered page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NormPoint {
    pub x: f32,
    pub y: f32,
}

/// A rectangle in page-normalised coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl NormRect {
    /// Builds a normalised rectangle from two corners, clamping to the page.
    pub fn from_points(a: NormPoint, b: NormPoint) -> Self {
        let x0 = a.x.min(b.x).clamp(0.0, 1.0);
        let x1 = a.x.max(b.x).clamp(0.0, 1.0);
        let y0 = a.y.min(b.y).clamp(0.0, 1.0);
        let y1 = a.y.max(b.y).clamp(0.0, 1.0);
        Self {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// Returns true when the rectangle is too small to be a useful crop.
    pub fn is_too_small(&self, width: u32, height: u32) -> bool {
        let r = self.pixel_rect(width, height);
        r.width < 8 || r.height < 8
    }

    /// Converts the normalised rectangle to pixel coordinates, rounding outward.
    pub fn pixel_rect(&self, width: u32, height: u32) -> PixelRect {
        if width == 0 || height == 0 {
            return PixelRect::default();
        }

        let mut x0 = (self.x.clamp(0.0, 1.0) * width as f32).floor() as u32;
        let mut y0 = (self.y.clamp(0.0, 1.0) * height as f32).floor() as u32;
        let mut x1 = ((self.x + self.w).clamp(0.0, 1.0) * width as f32).ceil() as u32;
        let mut y1 = ((self.y + self.h).clamp(0.0, 1.0) * height as f32).ceil() as u32;

        x0 = x0.min(width - 1);
        y0 = y0.min(height - 1);
        x1 = x1.max(x0 + 1).min(width);
        y1 = y1.max(y0 + 1).min(height);

        PixelRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }
    }
}

/// A pixel-aligned crop rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A pixel region that may start outside the page. Negative coordinates are
/// useful when a rotated selection crosses a page edge; the missing part is
/// filled with white instead of shifting the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelRegion {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Returns the axis-aligned pixel bounds of a rectangle after rotating it
/// clockwise about its centre.
pub fn rotated_pixel_region(rect: PixelRect, degrees: f32) -> PixelRegion {
    if rect.width == 0 || rect.height == 0 {
        return PixelRegion::default();
    }
    let theta = degrees.to_radians();
    if theta.abs() < 0.0001 {
        return PixelRegion {
            x: rect.x as i32,
            y: rect.y as i32,
            width: rect.width,
            height: rect.height,
        };
    }

    let center_x = rect.x as f32 + rect.width as f32 / 2.0;
    let center_y = rect.y as f32 + rect.height as f32 / 2.0;
    let half_width = rect.width as f32 / 2.0;
    let half_height = rect.height as f32 / 2.0;
    let cos = theta.cos();
    let sin = theta.sin();
    let corners = [
        (-half_width, -half_height),
        (half_width, -half_height),
        (half_width, half_height),
        (-half_width, half_height),
    ];
    let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
    let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (x, y) in corners {
        let rotated_x = center_x + x * cos - y * sin;
        let rotated_y = center_y + x * sin + y * cos;
        min_x = min_x.min(rotated_x);
        min_y = min_y.min(rotated_y);
        max_x = max_x.max(rotated_x);
        max_y = max_y.max(rotated_y);
    }

    let x0 = min_x.floor() as i32;
    let y0 = min_y.floor() as i32;
    PixelRegion {
        x: x0,
        y: y0,
        width: (max_x.ceil() as i32 - x0).max(1) as u32,
        height: (max_y.ceil() as i32 - y0).max(1) as u32,
    }
}

/// Copies a possibly out-of-page region into a white image.
pub fn crop_region_with_white(image: &RgbaImage, region: PixelRegion) -> Option<RgbaImage> {
    if region.width == 0 || region.height == 0 {
        return None;
    }
    let mut output = RgbaImage::from_pixel(region.width, region.height, Rgba([255, 255, 255, 255]));
    let source_x0 = region.x.max(0) as i64;
    let source_y0 = region.y.max(0) as i64;
    let source_x1 = (region.x as i64 + region.width as i64).min(image.width() as i64);
    let source_y1 = (region.y as i64 + region.height as i64).min(image.height() as i64);
    if source_x1 <= source_x0 || source_y1 <= source_y0 {
        return Some(output);
    }

    let source = image::imageops::crop_imm(
        image,
        source_x0 as u32,
        source_y0 as u32,
        (source_x1 - source_x0) as u32,
        (source_y1 - source_y0) as u32,
    )
    .to_image();
    image::imageops::replace(
        &mut output,
        &source,
        source_x0 - region.x as i64,
        source_y0 - region.y as i64,
    );
    Some(output)
}

/// Minimum output zoom factor.
pub const MIN_ZOOM: f32 = 0.8;
/// Maximum output zoom factor.
pub const MAX_ZOOM: f32 = 4.0;
fn default_zoom() -> f32 {
    1.0
}

/// The output transformation settings for a selection.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Number of clockwise 90-degree turns applied to the output image.
    pub quarter_turns: u8,
    /// Clockwise rotation of the selection rectangle on the page, in degrees.
    /// The exporter samples this rotated rectangle and writes it upright.
    pub tilt_degrees: f32,
    /// Centre zoom multiplier. Values below 1 reveal page pixels around the
    /// selection; values above 1 crop into the selection.
    #[serde(default = "default_zoom")]
    pub zoom: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            quarter_turns: 0,
            tilt_degrees: 0.0,
            zoom: 1.0,
        }
    }
}

impl Transform {
    pub fn rotate_cw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 1) % 4;
    }

    pub fn rotate_ccw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 3) % 4;
    }

    /// Rotation is baked into the effective selection rectangle, so only the
    /// output quarter turns and zoom are applied to the extracted image.
    pub fn without_zoom(self) -> Self {
        Self { zoom: 1.0, ..self }
    }
}

/// A named destination for crops. Older projects stored a shared output
/// transformation here; new projects keep transformations on each selection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BufferSection {
    pub name: String,
    pub transform: Transform,
}

impl BufferSection {
    pub fn new(_index: usize) -> Self {
        Self {
            name: "Buffer".into(),
            transform: Transform::default(),
        }
    }
}

/// A low-resolution crop kept in memory so buffer thumbnails can be
/// regenerated when rotation, tilt, or zoom changes.
#[derive(Clone, Debug)]
pub struct ThumbSource {
    pub image: Arc<RgbaImage>,
    /// The selection's pixel dimensions inside `image`, before quarter turns.
    pub selection_width: u32,
    pub selection_height: u32,
}

/// One user-drawn selection on a page.
#[derive(Clone, Debug)]
pub struct Crop {
    pub id: u64,
    pub document_id: u64,
    pub page: usize,
    pub rect: NormRect,
    pub buffer: usize,
    pub transform: Transform,
    /// A low-resolution crop kept in memory so buffer thumbnails can be
    /// regenerated when rotation, tilt, or zoom changes.
    pub thumb_source: Option<ThumbSource>,
}

impl Crop {
    /// The actual page region represented by this crop. Zone zoom scales the
    /// stored rectangle uniformly around its centre, so the zone and the
    /// rendered image always keep the same aspect ratio.
    pub fn effective_rect(&self) -> NormRect {
        zoomed_rect(self.rect, self.transform.zoom)
    }

    pub fn render_transform(&self) -> Transform {
        self.transform.without_zoom()
    }
}

/// Scales a rectangle around its centre by `1 / zoom`. When a zoom-out would
/// cross the page edge, the scale is reduced uniformly so the rectangle keeps
/// its aspect ratio and stays inside the page.
pub fn zoomed_rect(base: NormRect, zoom: f32) -> NormRect {
    let zoom = if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    };
    if base.w <= 0.0 || base.h <= 0.0 || (zoom - 1.0).abs() < 0.0001 {
        return base;
    }

    let center_x = base.x + base.w / 2.0;
    let center_y = base.y + base.h / 2.0;
    let fit_x = (2.0 * center_x.min(1.0 - center_x) / base.w).max(0.0);
    let fit_y = (2.0 * center_y.min(1.0 - center_y) / base.h).max(0.0);
    let scale = (1.0 / zoom).min(fit_x).min(fit_y);
    let width = base.w * scale;
    let height = base.h * scale;

    NormRect {
        x: center_x - width / 2.0,
        y: center_y - height / 2.0,
        w: width,
        h: height,
    }
}

/// Expands a pixel rectangle around its centre for zoom-out context. Margins
/// stay equal on both sides and inside the page, so the selection remains
/// exactly centred for the transform pipeline.
#[cfg(test)]
pub fn expand_pixel_rect(
    rect: PixelRect,
    page_width: u32,
    page_height: u32,
    requested_factor: f32,
) -> PixelRect {
    if rect.width == 0 || rect.height == 0 {
        return rect;
    }
    let requested = if requested_factor.is_finite() {
        requested_factor.max(1.0)
    } else {
        1.0
    };

    let requested_margin_x = (rect.width as f32 * (requested - 1.0) / 2.0).ceil() as u32;
    let requested_margin_y = (rect.height as f32 * (requested - 1.0) / 2.0).ceil() as u32;
    let margin_x = requested_margin_x
        .min(rect.x)
        .min(page_width.saturating_sub(rect.x.saturating_add(rect.width)));
    let margin_y = requested_margin_y
        .min(rect.y)
        .min(page_height.saturating_sub(rect.y.saturating_add(rect.height)));

    PixelRect {
        x: rect.x - margin_x,
        y: rect.y - margin_y,
        width: rect.width + margin_x * 2,
        height: rect.height + margin_y * 2,
    }
}

/// Applies quarter turns, tilt, and zoom to an image that may include context
/// around the selection. `selection_width` and `selection_height` are the
/// selection's pixel dimensions in the input image, before quarter turns.
pub fn apply_transform_with_focus(
    mut image: RgbaImage,
    transform: Transform,
    selection_width: u32,
    selection_height: u32,
) -> RgbaImage {
    // The crop rectangle is stored unrotated. `image` contains the selection
    // plus enough context to cover its rotated bounds, so undo the selection
    // rotation and cut the upright rectangle out of the middle.
    image = apply_rotation(
        image,
        transform.tilt_degrees,
        selection_width,
        selection_height,
    );

    let turns = transform.quarter_turns % 4;
    for _ in 0..turns {
        image = rotate90(&image);
    }

    let (output_width, output_height) = if turns % 2 == 1 {
        (selection_height, selection_width)
    } else {
        (selection_width, selection_height)
    };
    apply_zoom(image, transform.zoom, output_width, output_height)
}

fn apply_rotation(
    image: RgbaImage,
    degrees: f32,
    selection_width: u32,
    selection_height: u32,
) -> RgbaImage {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return image;
    }
    let selection_width = selection_width.clamp(1, width);
    let selection_height = selection_height.clamp(1, height);

    let rotated = if degrees.abs() < 0.01 {
        image
    } else {
        rotate_about_center(
            &image,
            -degrees.to_radians(),
            Interpolation::Bilinear,
            Border::Constant(Rgba([255, 255, 255, 255])),
        )
    };
    let x = (width - selection_width) / 2;
    let y = (height - selection_height) / 2;
    image::imageops::crop_imm(&rotated, x, y, selection_width, selection_height).to_image()
}

fn apply_zoom(image: RgbaImage, zoom: f32, output_width: u32, output_height: u32) -> RgbaImage {
    let zoom = if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        1.0
    };
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return image;
    }

    let output_width = output_width.clamp(1, width);
    let output_height = output_height.clamp(1, height);
    let crop_width = ((output_width as f32 / zoom).round() as u32).clamp(1, width);
    let crop_height = ((output_height as f32 / zoom).round() as u32).clamp(1, height);

    if crop_width == width
        && crop_height == height
        && output_width == width
        && output_height == height
    {
        return image;
    }

    let x = (width - crop_width) / 2;
    let y = (height - crop_height) / 2;
    let cropped = image::imageops::crop_imm(&image, x, y, crop_width, crop_height).to_image();
    if cropped.width() == output_width && cropped.height() == output_height {
        return cropped;
    }
    image::imageops::resize(
        &cropped,
        output_width,
        output_height,
        image::imageops::FilterType::Triangle,
    )
}

#[cfg(test)]
mod tests;
