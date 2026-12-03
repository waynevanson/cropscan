use super::*;

impl CropScanApp {
    /// Controls for the selection focused by the buffer. They stay in the PDF
    /// view instead of opening a separate single-selection page.
    pub(super) fn render_selection_controls(
        &self,
        id: u64,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return div();
        };
        let transform = crop.transform;
        let zoom_fraction = ((transform.zoom - MIN_ZOOM) / (MAX_ZOOM - MIN_ZOOM)).clamp(0.0, 1.0);
        let tilt_fraction = ((transform.tilt_degrees + 180.0) / 360.0).clamp(0.0, 1.0);
        let zoom_slider = slider_track(self.zoom_slider_bounds.clone(), zoom_fraction, *theme);
        let tilt_slider = slider_track(self.tilt_slider_bounds.clone(), tilt_fraction, *theme);

        let zone_card = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_color(theme.text)
            .child(section_label("ZONE", theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(64.0))
                            .text_xs()
                            .text_color(theme.muted)
                            .child("Zoom"),
                    )
                    .child(
                        div()
                            .w(px(52.0))
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{:.0}%", transform.zoom * 100.0)),
                    )
                    .child(
                        div()
                            .id(("zoom-slider", id))
                            .flex_1()
                            .h(px(28.0))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.begin_zoom_drag(id, event.position, cx)
                                }),
                            )
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                            )
                            .child(zoom_slider),
                    ),
            );

        let transformations_card =
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .bg(theme.panel_bg)
                .text_color(theme.text)
                .child(section_label("TRANSFORMATIONS", theme))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .w(px(64.0))
                                .text_xs()
                                .text_color(theme.muted)
                                .child("Rotation"),
                        )
                        .child(
                            action_button("-90", !self.busy, theme)
                                .id(("selection-rotate-ccw", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.rotate_crop(id, false, cx)
                                    }))
                                }),
                        )
                        .child(
                            action_button("+90", !self.busy, theme)
                                .id(("selection-rotate-cw", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.rotate_crop(id, true, cx)
                                    }))
                                }),
                        )
                        .child(div().flex_1())
                        .child(
                            action_button("Reset", !self.busy, theme)
                                .id(("selection-reset", id))
                                .when(!self.busy, |button| {
                                    button.on_click(cx.listener(move |this, _, _, cx| {
                                        this.reset_crop_transform(id, cx)
                                    }))
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(64.0))
                                .text_xs()
                                .text_color(theme.muted)
                                .child("Angle"),
                        )
                        .child(
                            div()
                                .w(px(52.0))
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("{:+.0} deg", transform.tilt_degrees)),
                        )
                        .child(
                            div()
                                .id(("tilt-slider", id))
                                .flex_1()
                                .h(px(28.0))
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                        this.begin_tilt_drag(id, event.position, cx)
                                    }),
                                )
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                                )
                                .on_mouse_up_out(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                                )
                                .child(tilt_slider),
                        ),
                );

        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .border_t_1()
            .border_color(theme.border)
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(section_label("SELECTION", theme))
                    .child(div().flex_1())
                    .child(
                        action_button("Deselect", !self.busy, theme)
                            .id("selection-deselect")
                            .when(!self.busy, |button| {
                                button.on_click(cx.listener(|this, _, _, cx| {
                                    this.open_selection = None;
                                    this.reset_page_view();
                                    this.status = "Selection deselected.".into();
                                    cx.notify();
                                }))
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap_3()
                    .child(zone_card)
                    .child(transformations_card),
            )
    }
}
