use super::*;

impl CropScanApp {
    pub(super) fn render_client_titlebar(&self, window: &Window, theme: &Theme) -> Div {
        let controls = window.window_controls();
        let active = window.is_window_active();
        let maximized = matches!(
            window.window_decorations(),
            Decorations::Client { tiling } if tiling.is_tiled()
        );
        let title_color = if active { theme.text } else { theme.muted };

        let mut drag_area = div()
            .id("titlebar-drag")
            .flex()
            .items_center()
            .gap_2()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_mouse_down(MouseButton::Left, |event, window, _| {
                if event.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            });
        if controls.window_menu {
            drag_area = drag_area.on_mouse_down(MouseButton::Right, |event, window, _| {
                window.show_window_menu(event.position);
            });
        }
        drag_area = drag_area
            .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(theme.accent))
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(title_color)
                    .truncate()
                    .child(self.window_title()),
            );

        let mut window_buttons = Vec::new();
        if controls.minimize {
            window_buttons.push(
                window_control_button("window-minimize", "−", false, theme)
                    .on_click(|_, window, _| window.minimize_window())
                    .into_any_element(),
            );
        }
        if controls.maximize {
            let label = if maximized { "❐" } else { "□" };
            window_buttons.push(
                window_control_button("window-maximize", label, false, theme)
                    .on_click(|_, window, _| window.zoom_window())
                    .into_any_element(),
            );
        }
        window_buttons.push(
            window_control_button("window-close", "×", true, theme)
                .on_click(|_, _, cx| cx.quit())
                .into_any_element(),
        );

        div()
            .h(px(36.0))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .bg(if active {
                theme.panel_bg
            } else {
                theme.sidebar_bg
            })
            .border_b_1()
            .border_color(theme.border)
            .child(drag_area)
            .children(window_buttons)
    }
}
