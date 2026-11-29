use super::*;

impl CropScanApp {
    pub(super) fn render_sidebar(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let content = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .text_color(theme.text)
            .child(self.render_project_output_accordion(theme, cx))
            .child(self.render_pdfs_accordion(theme, window, cx))
            .child(self.render_buffer_selections_accordion(theme, cx));

        div()
            .h_full()
            .w(px(self.sidebar_width))
            .flex_shrink_0()
            .relative()
            .flex()
            .flex_col()
            .bg(theme.sidebar_bg)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.text)
                            .child("CropScan"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted)
                            .child("Scanned pages in. Straightened images out."),
                    ),
            )
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(
                div()
                    .p_3()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel_bg)
                    .child(
                        div()
                            .text_xs()
                            .text_color(if self.busy { theme.accent } else { theme.muted })
                            .child(self.status.clone()),
                    ),
            )
            .child(
                div()
                    .id("sidebar-resize-handle")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(px(6.0))
                    .cursor(CursorStyle::ResizeLeftRight)
                    .hover(move |style| style.bg(theme.accent.opacity(0.35)))
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::start_sidebar_resize))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    ),
            )
    }
}
