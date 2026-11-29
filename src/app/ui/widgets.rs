use super::*;

pub(super) fn section_label(text: &'static str, theme: &Theme) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.muted)
        .child(text)
}

pub(super) fn accordion_header(
    id: &'static str,
    title: &'static str,
    expanded: bool,
    theme: &Theme,
    action: Option<AnyElement>,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_2()
                .flex_1()
                .min_w_0()
                .cursor_pointer()
                .on_click(toggle)
                .child(
                    div()
                        .w(px(12.0))
                        .text_xs()
                        .text_color(theme.muted)
                        .child(if expanded { "▾" } else { "▸" }),
                )
                .child(section_label(title, theme)),
        )
        .children(action)
}

pub(super) fn empty_panel(message: &'static str, theme: &Theme) -> Div {
    div()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .text_xs()
        .text_color(theme.muted)
        .child(message)
}

pub(super) fn slider_track(
    bounds_cell: Rc<RefCell<Option<Bounds<Pixels>>>>,
    fraction: f32,
    theme: Theme,
) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            *bounds_cell.borrow_mut() = Some(bounds);
        },
        move |bounds, _, window, _| {
            let center_y = bounds.center().y.as_f32();
            let track_height = 4.0;
            let track = Bounds::new(
                Point::new(bounds.left(), px(center_y - track_height / 2.0)),
                gpui::size(bounds.size.width, px(track_height)),
            );
            window.paint_quad(fill(track, theme.border));

            let fraction = fraction.clamp(0.0, 1.0);
            let filled = Bounds::new(
                track.origin,
                gpui::size(px(track.size.width.as_f32() * fraction), track.size.height),
            );
            window.paint_quad(fill(filled, theme.accent));

            let knob_size = 14.0;
            let knob_center_x = track.left().as_f32() + track.size.width.as_f32() * fraction;
            let knob = Bounds::new(
                Point::new(
                    px(knob_center_x - knob_size / 2.0),
                    px(center_y - knob_size / 2.0),
                ),
                gpui::size(px(knob_size), px(knob_size)),
            );
            window.paint_quad(fill(knob, theme.accent));
        },
    )
    .size_full()
    .into_any_element()
}

pub(super) fn icon_button(label: &'static str, enabled: bool, theme: &Theme) -> Div {
    let button = div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(22.0))
        .h(px(22.0))
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel_bg)
        .text_xs()
        .line_height(px(22.0))
        .text_center()
        .text_color(theme.text)
        .child(label);

    if enabled {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
    } else {
        button.opacity(0.4)
    }
}

pub(super) fn action_button(label: impl Into<SharedString>, enabled: bool, theme: &Theme) -> Div {
    let button = div()
        .flex()
        .items_center()
        .justify_center()
        .px_3()
        .py_1()
        .rounded_md()
        .border_1()
        .border_color(theme.border)
        .bg(theme.panel_bg)
        .text_xs()
        .text_color(theme.text)
        .child(label.into());

    if enabled {
        button
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
    } else {
        button.opacity(0.4)
    }
}

pub(super) fn window_control_button(
    id: &'static str,
    label: &'static str,
    close: bool,
    theme: &Theme,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(34.0))
        .h(px(26.0))
        .rounded_md()
        .text_sm()
        .text_color(theme.muted)
        .cursor_pointer()
        .hover(move |style| {
            if close {
                style.bg(color(0xdc2626)).text_color(gpui::white())
            } else {
                style.bg(theme.hover).text_color(theme.text)
            }
        })
        .child(label)
}

pub(super) fn client_resize_handles() -> Vec<AnyElement> {
    let edge = px(6.0);
    let corner = px(12.0);

    vec![
        resize_handle(
            "window-resize-top",
            ResizeEdge::Top,
            CursorStyle::ResizeUpDown,
            div().top_0().left(corner).right(corner).h(edge),
        ),
        resize_handle(
            "window-resize-bottom",
            ResizeEdge::Bottom,
            CursorStyle::ResizeUpDown,
            div().bottom_0().left(corner).right(corner).h(edge),
        ),
        resize_handle(
            "window-resize-left",
            ResizeEdge::Left,
            CursorStyle::ResizeLeftRight,
            div().left_0().top(corner).bottom(corner).w(edge),
        ),
        resize_handle(
            "window-resize-right",
            ResizeEdge::Right,
            CursorStyle::ResizeLeftRight,
            div().right_0().top(corner).bottom(corner).w(edge),
        ),
        resize_handle(
            "window-resize-top-left",
            ResizeEdge::TopLeft,
            CursorStyle::ResizeUpLeftDownRight,
            div().top_0().left_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-top-right",
            ResizeEdge::TopRight,
            CursorStyle::ResizeUpRightDownLeft,
            div().top_0().right_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-bottom-left",
            ResizeEdge::BottomLeft,
            CursorStyle::ResizeUpRightDownLeft,
            div().bottom_0().left_0().w(corner).h(corner),
        ),
        resize_handle(
            "window-resize-bottom-right",
            ResizeEdge::BottomRight,
            CursorStyle::ResizeUpLeftDownRight,
            div().bottom_0().right_0().w(corner).h(corner),
        ),
    ]
}

pub(super) fn resize_handle(
    id: &'static str,
    edge: ResizeEdge,
    cursor: CursorStyle,
    element: Div,
) -> AnyElement {
    element
        .id(id)
        .absolute()
        .cursor(cursor)
        .on_mouse_down(MouseButton::Left, move |_, window, _| {
            window.start_window_resize(edge)
        })
        .into_any_element()
}
