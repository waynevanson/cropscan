use std::sync::Arc;

use image::{Rgba, RgbaImage};
use imageproc::geometric_transformations::{
    Border, Interpolation, rotate_about_center_no_crop, rotate90,
};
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

    /// Two crops may share an edge, but they may not share any area.
    pub fn overlaps(&self, other: &Self) -> bool {
        const EPSILON: f32 = 0.0001;
        self.x + EPSILON < other.x + other.w
            && self.x + self.w > other.x + EPSILON
            && self.y + EPSILON < other.y + other.h
            && self.y + self.h > other.y + EPSILON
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

/// The output orientation settings for a buffer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Number of clockwise 90-degree turns.
    pub quarter_turns: u8,
    /// Clockwise straightening/tilt angle in degrees.
    pub tilt_degrees: f32,
}

impl Transform {
    pub fn rotate_cw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 1) % 4;
    }

    pub fn rotate_ccw(&mut self) {
        self.quarter_turns = (self.quarter_turns + 3) % 4;
    }

    pub fn tilt_by(&mut self, degrees: f32) {
        self.tilt_degrees = ((self.tilt_degrees + degrees) * 10.0).round() / 10.0;
        self.tilt_degrees = self.tilt_degrees.clamp(-45.0, 45.0);
        if self.tilt_degrees.abs() < 0.05 {
            self.tilt_degrees = 0.0;
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn rotation_degrees(&self) -> u16 {
        u16::from(self.quarter_turns % 4) * 90
    }
}

/// A named destination for crops. Older projects stored a shared output
/// orientation here; new projects keep the orientation on each selection.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BufferSection {
    pub name: String,
    pub transform: Transform,
}

impl BufferSection {
    pub fn new(index: usize) -> Self {
        Self {
            name: format!("Buffer {}", index + 1),
            transform: Transform::default(),
        }
    }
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
    /// regenerated when rotation/tilt changes.
    pub thumb_source: Option<Arc<RgbaImage>>,
}

/// Crops a normalised rectangle out of an image.
pub fn crop_normalized(image: &RgbaImage, rect: NormRect) -> Option<RgbaImage> {
    let r = rect.pixel_rect(image.width(), image.height());
    if r.width == 0 || r.height == 0 {
        return None;
    }
    Some(image::imageops::crop_imm(image, r.x, r.y, r.width, r.height).to_image())
}

/// Applies the buffer's clockwise quarter turns, followed by its tilt.
pub fn apply_transform(image: RgbaImage, transform: Transform) -> RgbaImage {
    let mut output = image;
    for _ in 0..transform.quarter_turns % 4 {
        output = rotate90(&output);
    }

    if transform.tilt_degrees.abs() > 0.01 {
        output = rotate_about_center_no_crop(
            &output,
            transform.tilt_degrees.to_radians(),
            Interpolation::Bilinear,
            Border::Constant(Rgba([255, 255, 255, 255])),
        );
    }

    output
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
    fn touching_crops_do_not_overlap() {
        let a = NormRect {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        let b = NormRect {
            x: 0.3,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        let c = NormRect {
            x: 0.29,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };
        assert!(!a.overlaps(&b));
        assert!(a.overlaps(&c));
    }

    #[test]
    fn rotation_swaps_dimensions() {
        let image = RgbaImage::from_pixel(30, 10, Rgba([1, 2, 3, 255]));
        let rotated = apply_transform(
            image,
            Transform {
                quarter_turns: 1,
                tilt_degrees: 0.0,
            },
        );
        assert_eq!(rotated.dimensions(), (10, 30));
    }
}
