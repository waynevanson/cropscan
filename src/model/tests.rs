use super::*;
use image::RgbaImage;

#[test]
fn points_are_normalised() {
    let rect = NormRect::from_points(NormPoint { x: 0.8, y: 0.9 }, NormPoint { x: 0.2, y: 0.1 });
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
fn rotation_straightens_a_rotated_selection_without_exposing_white() {
    // The source contains the selection plus context, as the thumbnail and
    // export pipelines provide. Undoing the rotation must only sample real
    // source pixels from the centre.
    let image = RgbaImage::from_pixel(60, 40, Rgba([1, 2, 3, 255]));
    let rotated = apply_transform_with_focus(
        image,
        Transform {
            quarter_turns: 0,
            tilt_degrees: 12.5,
            zoom: 1.0,
        },
        30,
        20,
    );
    assert_eq!(rotated.dimensions(), (30, 20));
    assert!(rotated.pixels().all(|pixel| *pixel == Rgba([1, 2, 3, 255])));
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

#[test]
fn rotated_pixel_region_is_the_axis_aligned_rotated_bounds() {
    let rect = PixelRect {
        x: 10,
        y: 20,
        width: 40,
        height: 20,
    };
    assert_eq!(
        rotated_pixel_region(rect, 0.0),
        PixelRegion {
            x: 10,
            y: 20,
            width: 40,
            height: 20,
        }
    );
    assert_eq!(
        rotated_pixel_region(rect, 90.0),
        PixelRegion {
            x: 20,
            y: 10,
            width: 20,
            height: 40,
        }
    );
}
