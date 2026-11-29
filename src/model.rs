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
    /// Number of clockwise 90-degree turns.
    pub quarter_turns: u8,
    /// Clockwise straightening/tilt angle in degrees.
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

    /// Rotation and tilt are applied to the effective selection zone, which is
    /// already baked into the crop rectangle. Zoom is only slider metadata.
    pub fn without_zoom(self) -> Self {
        Self { zoom: 1.0, ..self }
    }
}

/// A named destination for crops. Older projects stored a shared output
/// transformation here; new projects keep transformations on each selection.
#[derive(Clone, Debug, Serialize, Deserialize)]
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
    let turns = transform.quarter_turns % 4;
    for _ in 0..turns {
        image = rotate90(&image);
    }

    let (output_width, output_height) = if turns % 2 == 1 {
        (selection_height, selection_width)
    } else {
        (selection_width, selection_height)
    };
    image = apply_tilt(image, transform.tilt_degrees);
    apply_zoom(image, transform.zoom, output_width, output_height)
}

fn apply_tilt(image: RgbaImage, degrees: f32) -> RgbaImage {
    if degrees.abs() < 0.01 {
        return image;
    }
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return image;
    }

    let theta = degrees.to_radians();
    let cos = theta.cos().abs();
    let sin = theta.sin().abs();
    let w = width as f32;
    let h = height as f32;
    let max_scale_x = w / (w * cos + h * sin);
    let max_scale_y = h / (w * sin + h * cos);
    let scale = max_scale_x.min(max_scale_y).min(1.0) * 0.999;

    let rotated = rotate_about_center(
        &image,
        theta,
        Interpolation::Bilinear,
        Border::Constant(Rgba([255, 255, 255, 255])),
    );
    let crop_width = ((w * scale).floor() as u32).clamp(1, width);
    let crop_height = ((h * scale).floor() as u32).clamp(1, height);
    let x = (width - crop_width) / 2;
    let y = (height - crop_height) / 2;
    let cropped = image::imageops::crop_imm(&rotated, x, y, crop_width, crop_height).to_image();
    image::imageops::resize(
        &cropped,
        width,
        height,
        image::imageops::FilterType::Triangle,
    )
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

/// Scales an image down so its longest side is at most `max_side`.
pub fn downscale_to_fit(image: RgbaImage, max_side: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= max_side || longest == 0 {
        return image;
    }

    let scale = max_side as f32 / longest as f32;
    let new_width = ((width as f32 * scale).round() as u32).max(1);
    let new_height = ((height as f32 * scale).round() as u32).max(1);
    image::imageops::resize(
        &image,
        new_width,
        new_height,
        image::imageops::FilterType::Triangle,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::RgbaImage;

    #[test]
    fn points_are_normalised() {
        let rect =
            NormRect::from_points(NormPoint { x: 0.8, y: 0.9 }, NormPoint { x: 0.2, y: 0.1 });
        assert!((rect.x - 0.2).abs() < 1e-6);
        assert!((rect.y - 0.1).abs() < 1e-6);
        assert!((rect.w - 0.6).abs() < 1e-6);
        assert!((rect.h - 0.8).abs() < 1e-6);
    }

    #[test]
    fn pixel_rect_is_clamped_and_non_empty() {
        let image = RgbaImage::new(100, 50);
        let rect = NormRect {
            x: 0.999,
            y: 0.999,
            w: 0.5,
            h: 0.5,
        };
        let px = rect.pixel_rect(image.width(), image.height());
        assert!(px.x < 100);
        assert!(px.y < 50);
        assert!(px.width >= 1);
        assert!(px.height >= 1);
    }

    #[test]
    fn rotation_swaps_dimensions() {
        let image = RgbaImage::from_pixel(30, 10, Rgba([1, 2, 3, 255]));
        let rotated = apply_transform_with_focus(
            image,
            Transform {
                quarter_turns: 1,
                tilt_degrees: 0.0,
                zoom: 1.0,
            },
            30,
            10,
        );
        assert_eq!(rotated.dimensions(), (10, 30));
    }

    #[test]
    fn tilt_keeps_the_canvas_size_and_only_uses_source_pixels() {
        let image = RgbaImage::from_pixel(30, 20, Rgba([1, 2, 3, 255]));
        let tilted = apply_transform_with_focus(
            image,
            Transform {
                quarter_turns: 0,
                tilt_degrees: 12.5,
                zoom: 1.0,
            },
            30,
            20,
        );
        assert_eq!(tilted.dimensions(), (30, 20));
        assert!(tilted.pixels().all(|pixel| *pixel == Rgba([1, 2, 3, 255])));
    }

    #[test]
    fn zoom_keeps_the_canvas_size() {
        let image = RgbaImage::from_pixel(20, 10, Rgba([10, 20, 30, 255]));
        let zoomed = apply_transform_with_focus(
            image,
            Transform {
                quarter_turns: 0,
                tilt_degrees: 0.0,
                zoom: 2.0,
            },
            20,
            10,
        );
        assert_eq!(zoomed.dimensions(), (20, 10));
        assert!(
            zoomed
                .pixels()
                .all(|pixel| *pixel == Rgba([10, 20, 30, 255]))
        );
    }

    #[test]
    fn zone_zoom_preserves_aspect_ratio_and_stays_inside_the_page() {
        let base = NormRect {
            x: 0.3,
            y: 0.2,
            w: 0.4,
            h: 0.3,
        };
        let zoomed_in = zoomed_rect(base, 2.0);
        assert!((zoomed_in.w / zoomed_in.h - base.w / base.h).abs() < 1e-6);
        assert!((zoomed_in.w - base.w / 2.0).abs() < 1e-6);
        assert!((zoomed_in.h - base.h / 2.0).abs() < 1e-6);

        let zoomed_out = zoomed_rect(base, 0.8);
        assert!((zoomed_out.w / zoomed_out.h - base.w / base.h).abs() < 1e-6);
        assert!(zoomed_out.x >= 0.0);
        assert!(zoomed_out.y >= 0.0);
        assert!(zoomed_out.x + zoomed_out.w <= 1.0);
        assert!(zoomed_out.y + zoomed_out.h <= 1.0);
    }

    #[test]
    fn pixel_expansion_stays_inside_the_page() {
        let centered = PixelRect {
            x: 400,
            y: 400,
            width: 200,
            height: 200,
        };
        let expanded = expand_pixel_rect(centered, 1000, 1000, 1.25);
        assert_eq!(
            expanded,
            PixelRect {
                x: 375,
                y: 375,
                width: 250,
                height: 250,
            }
        );

        let at_edge = PixelRect {
            x: 0,
            y: 400,
            width: 200,
            height: 200,
        };
        let expanded = expand_pixel_rect(at_edge, 1000, 1000, 1.25);
        assert_eq!(expanded.x, 0);
        assert_eq!(expanded.width, 200);
        assert_eq!(expanded.y, 375);
        assert_eq!(expanded.height, 250);
    }

    #[test]
    fn zooming_out_uses_context_and_preserves_selection_size() {
        let image = RgbaImage::from_pixel(10, 10, Rgba([10, 20, 30, 255]));
        let zoomed = apply_transform_with_focus(
            image,
            Transform {
                quarter_turns: 0,
                tilt_degrees: 0.0,
                zoom: 0.8,
            },
            8,
            8,
        );
        assert_eq!(zoomed.dimensions(), (8, 8));
    }
}
