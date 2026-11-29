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

#[test]
fn selection_page_context_keeps_the_page_aspect_and_centres_the_selection() {
    let viewer = Bounds::new(
        Point::new(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
    );
    let page_aspect = 0.75;
    let rect = NormRect {
        x: 0.2,
        y: 0.3,
        w: 0.4,
        h: 0.2,
    };

    for turns in 0..4 {
        let selection_aspect = if turns % 2 == 0 {
            rect.w * page_aspect / rect.h
        } else {
            rect.h / (rect.w * page_aspect)
        };
        let page = selection_page_bounds(viewer, page_aspect, rect, turns, selection_aspect)
            .expect("the page should have bounds");

        assert!((page.size.width.as_f32() / page.size.height.as_f32() - page_aspect).abs() < 1e-4);
        let center_x = page.left().as_f32() + (rect.x + rect.w / 2.0) * page.size.width.as_f32();
        let center_y = page.top().as_f32() + (rect.y + rect.h / 2.0) * page.size.height.as_f32();
        assert!((center_x - viewer.center().x.as_f32()).abs() < 1e-3);
        assert!((center_y - viewer.center().y.as_f32()).abs() < 1e-3);
    }
}

#[test]
fn viewer_resize_maps_handles_through_quarter_turns() {
    assert_eq!(
        view_handle_in_page(CropHandle::TopLeft, 0),
        CropHandle::TopLeft
    );
    assert_eq!(view_handle_in_page(CropHandle::Top, 1), CropHandle::Left);
    assert_eq!(view_handle_in_page(CropHandle::Right, 1), CropHandle::Top);
    assert_eq!(
        view_handle_in_page(CropHandle::TopLeft, 1),
        CropHandle::BottomLeft
    );
    assert_eq!(
        view_handle_in_page(CropHandle::TopLeft, 2),
        CropHandle::BottomRight
    );
    assert_eq!(
        view_handle_in_page(CropHandle::TopLeft, 3),
        CropHandle::TopRight
    );
}

#[test]
fn viewer_resize_delta_follows_the_viewer_rotation() {
    let delta = selection_resize_delta(1, 0.1, -0.2, 0.5, 0.25);
    assert!((delta.x + 0.1).abs() < 1e-6);
    assert!((delta.y + 0.025).abs() < 1e-6);

    let delta = selection_resize_delta(2, 0.1, -0.2, 0.5, 0.25);
    assert!((delta.x + 0.05).abs() < 1e-6);
    assert!((delta.y - 0.05).abs() < 1e-6);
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
fn dragging_a_handle_past_the_viewer_reaches_the_page_edge() {
    let viewer = Bounds::new(
        Point::new(px(100.0), px(100.0)),
        gpui::size(px(800.0), px(600.0)),
    );
    let rect = NormRect {
        x: 0.2,
        y: 0.2,
        w: 0.3,
        h: 0.4,
    };

    let pinned = pinned_to_page_edge(
        rect,
        CropHandle::TopLeft,
        0,
        viewer,
        Point::new(px(50.0), px(50.0)),
    );
    assert!(pinned.x.abs() < 1e-6);
    assert!(pinned.y.abs() < 1e-6);
    assert!((pinned.w - 0.5).abs() < 1e-6);
    assert!((pinned.h - 0.6).abs() < 1e-6);

    let pinned = pinned_to_page_edge(
        rect,
        CropHandle::BottomRight,
        0,
        viewer,
        Point::new(px(1000.0), px(800.0)),
    );
    assert!((pinned.x + pinned.w - 1.0).abs() < 1e-6);
    assert!((pinned.y + pinned.h - 1.0).abs() < 1e-6);
    assert!((pinned.x - 0.2).abs() < 1e-6);
    assert!((pinned.y - 0.2).abs() < 1e-6);

    // A quarter turn maps the viewer's top handle to the page's left edge.
    let pinned = pinned_to_page_edge(
        rect,
        CropHandle::Top,
        1,
        viewer,
        Point::new(px(500.0), px(50.0)),
    );
    assert!(pinned.x.abs() < 1e-6);
    assert!((pinned.w - 0.5).abs() < 1e-6);
    assert!((pinned.y - 0.2).abs() < 1e-6);
    assert!((pinned.h - 0.4).abs() < 1e-6);
}

#[test]
fn pinning_a_quarter_turned_corner_only_moves_the_dragged_axis() {
    let viewer = Bounds::new(
        Point::new(px(100.0), px(100.0)),
        gpui::size(px(800.0), px(600.0)),
    );
    let rect = NormRect {
        x: 0.2,
        y: 0.2,
        w: 0.3,
        h: 0.4,
    };

    // With one quarter turn the viewer's top edge is the page's left edge.
    // Dragging straight up must not also push the page's right edge.
    let pinned = pinned_to_page_edge(
        rect,
        CropHandle::TopRight,
        1,
        viewer,
        Point::new(px(500.0), px(50.0)),
    );
    assert!(pinned.x.abs() < 1e-6);
    assert!((pinned.x + pinned.w - 0.5).abs() < 1e-6);
    assert!((pinned.y - 0.2).abs() < 1e-6);
    assert!((pinned.h - 0.4).abs() < 1e-6);
}
