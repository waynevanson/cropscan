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

#[test]
fn rotated_hit_testing_follows_the_selection_angle() {
    let bounds = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(100.0), px(20.0)),
    );
    assert!(point_in_rotated_bounds(bounds.center(), bounds, 45.0));
    // Inside the unrotated box, but outside the rectangle once it is rotated.
    assert!(!point_in_rotated_bounds(
        Point::new(px(5.0), px(5.0)),
        bounds,
        45.0
    ));
}

#[test]
fn rotated_resize_keeps_the_opposite_local_edge_fixed() {
    let original = NormRect {
        x: 0.2,
        y: 0.2,
        w: 0.2,
        h: 0.2,
    };
    let resized = resized_rotated_rect_local(
        original,
        CropHandle::Right,
        NormPoint { x: 0.1, y: 0.0 },
        0.01,
        0.01,
        90.0,
        1.0,
    );
    assert!((resized.w - 0.3).abs() < 1e-6);
    assert!((resized.h - 0.2).abs() < 1e-6);
    assert!((resized.x - 0.15).abs() < 1e-6);
    assert!((resized.y - 0.25).abs() < 1e-6);
}

#[test]
fn rotation_is_available_just_outside_a_corner() {
    let bounds = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(100.0), px(50.0)),
    );
    let top_right = Point::new(px(100.0), px(0.0));

    assert!(outside_corner_rotation_distance(top_right, bounds, 0.0).is_none());
    assert!(
        outside_corner_rotation_distance(Point::new(px(90.0), px(10.0)), bounds, 0.0).is_none()
    );
    assert!(
        outside_corner_rotation_distance(Point::new(px(110.0), px(-10.0)), bounds, 0.0).is_some()
    );
    assert!(
        outside_corner_rotation_distance(Point::new(px(100.0), px(-30.0)), bounds, 0.0).is_none()
    );

    // The corner moves with the selection, so the affordance does too.
    assert!(
        outside_corner_rotation_distance(Point::new(px(85.0), px(85.0)), bounds, 90.0).is_some()
    );
    assert!(
        outside_corner_rotation_distance(Point::new(px(110.0), px(-10.0)), bounds, 90.0).is_none()
    );
}

#[test]
fn rotate_handle_sits_outside_the_hovered_corner() {
    let bounds = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(100.0), px(50.0)),
    );
    let handle =
        corner_rotation_handle_center(bounds, 0.0, CropHandle::TopRight).expect("corner handle");
    assert!(handle.x > bounds.right());
    assert!(handle.y < bounds.top());
    let distance = ((handle.x - bounds.right()).as_f32().powi(2)
        + (handle.y - bounds.top()).as_f32().powi(2))
    .sqrt();
    assert!((distance - 26.0).abs() < 1e-3);

    // The drawn circle is part of the hover region that reveals it.
    assert!(outside_corner_rotation_distance(handle, bounds, 0.0).is_some());
    // Edge midpoints have a resize node but no rotate handle.
    assert!(corner_rotation_handle_center(bounds, 0.0, CropHandle::Right).is_none());
}

#[test]
fn focusing_a_selection_leaves_a_twenty_percent_margin() {
    let rect = NormRect {
        x: 0.3,
        y: 0.3,
        w: 0.2,
        h: 0.2,
    };

    let view = focus_view_for_bounds(selection_norm_bounds(rect, 0.0, 1.0));

    assert!((view.x - 0.26).abs() < 1e-6);
    assert!((view.y - 0.26).abs() < 1e-6);
    assert!((view.w - 0.28).abs() < 1e-6);
    assert!((view.h - 0.28).abs() < 1e-6);
}

#[test]
fn focusing_a_selection_stays_inside_the_page() {
    let rect = NormRect {
        x: 0.0,
        y: 0.0,
        w: 0.1,
        h: 0.1,
    };

    let view = focus_view_for_bounds(selection_norm_bounds(rect, 0.0, 1.0));

    assert!(view.x.abs() < 1e-6);
    assert!(view.y.abs() < 1e-6);
    assert!((view.w - 0.14).abs() < 1e-6);
    assert!((view.h - 0.14).abs() < 1e-6);
}

#[test]
fn a_full_page_view_matches_the_fitted_page() {
    let canvas = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
    );
    let page_aspect = 0.75;
    let full = NormRect {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    let view = page_view_bounds(canvas, page_aspect, full);
    let fitted = fit_bounds(canvas, page_aspect);

    assert!((view.left() - fitted.left()).as_f32().abs() < 1e-4);
    assert!((view.top() - fitted.top()).as_f32().abs() < 1e-4);
    assert!((view.size.width - fitted.size.width).as_f32().abs() < 1e-4);
    assert!((view.size.height - fitted.size.height).as_f32().abs() < 1e-4);
}

#[test]
fn zooming_into_a_selection_makes_the_page_larger_on_screen() {
    let canvas = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
    );
    let page_aspect = 0.75;
    let full = page_view_bounds(
        canvas,
        page_aspect,
        NormRect {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        },
    );
    let focused = focus_view_for_bounds(selection_norm_bounds(
        NormRect {
            x: 0.3,
            y: 0.3,
            w: 0.2,
            h: 0.2,
        },
        0.0,
        page_aspect,
    ));
    let focused = page_view_bounds(canvas, page_aspect, focused);

    assert!(focused.size.height > full.size.height);
    assert!(focused.size.width > full.size.width);
}

#[test]
fn rotating_the_page_round_trips_selection_points() {
    let aspect = 0.75;
    for degrees in [0.0, 90.0, -37.5, 173.0] {
        let point = NormPoint { x: 0.31, y: 0.72 };
        let display = page_point_to_display(point, aspect, degrees);
        let restored = display_point_to_page(display, aspect, degrees);
        assert!((restored.x - point.x).abs() < 1e-4);
        assert!((restored.y - point.y).abs() < 1e-4);
    }
}

#[test]
fn selection_view_rotation_applies_quarter_turns_and_undoes_tilt() {
    let transform = Transform {
        quarter_turns: 1,
        tilt_degrees: 12.0,
        zoom: 1.0,
    };

    assert!((selection_view_rotation(&transform) - 78.0).abs() < 1e-6);
}

#[test]
fn selection_geometry_is_upright_in_its_output_orientation() {
    let rect = NormRect {
        x: 0.2,
        y: 0.3,
        w: 0.3,
        h: 0.2,
    };
    let tilt = 12.0;
    let transform = Transform {
        quarter_turns: 1,
        tilt_degrees: tilt,
        zoom: 1.0,
    };
    let rotation = selection_view_rotation(&transform);
    let (_, angle) = crop_display_rect(rect, tilt, 0.75, rotation);

    assert!((angle - 90.0).abs() < 1e-6);
}
