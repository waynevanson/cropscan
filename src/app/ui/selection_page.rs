use super::*;

impl CropScanApp {
    pub(super) fn render_selection_page(
        &self,
        id: u64,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(crop) = self.crops.iter().find(|crop| crop.id == id) else {
            return div();
        };
        let page = crop.page;
        let document_id = crop.document_id;
        let transform = crop.transform;
        let document_name = self
            .documents
            .iter()
            .find(|document| document.id == document_id)
            .map(|document| document.name.clone())
            .unwrap_or_else(|| "Missing PDF".into());
        let viewer_aspect = self.detail_render(id).and_then(|render| {
            let size = render.size(0);
            (size.width.0 > 0 && size.height.0 > 0)
                .then(|| size.width.0 as f32 / size.height.0 as f32)
        });
        let page_render = self.page_render_for(document_id, page);
        let page_aspect = page_render
            .as_ref()
            .and_then(|render| {
                let size = render.size(0);
                (size.width.0 > 0 && size.height.0 > 0)
                    .then(|| size.width.0 as f32 / size.height.0 as f32)
            })
            .or_else(|| {
                self.documents
                    .iter()
                    .find(|document| document.id == document_id)
                    .and_then(|document| document.page_sizes.get(page))
                    .and_then(|(width, height)| {
                        (*width > 0.0 && *height > 0.0).then(|| width / height)
                    })
            });
        // Draw the PDF page behind the selection at all times so the viewer
        // shows the same surrounding content as the PDF view. The page keeps
        // its aspect ratio and is centred on the selection, which stays at the
        // centre of the viewer.
        let page_context: Option<AnyElement> =
            page_render.zip(page_aspect).map(|(render, page_aspect)| {
                let effective = crop.effective_rect();
                let quarter_turns = transform.quarter_turns;
                let selection_aspect = viewer_aspect;
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let Some(selection_aspect) = selection_aspect else {
                            return;
                        };
                        let Some(page_bounds) = selection_page_bounds(
                            bounds,
                            page_aspect,
                            effective,
                            quarter_turns,
                            selection_aspect,
                        ) else {
                            return;
                        };
                        let _ = window.paint_image(
                            bounds,
                            page_bounds,
                            Corners::default(),
                            render.clone(),
                            0,
                            false,
                        );
                    },
                )
                .size_full()
                .absolute()
                .inset_0()
                .into_any_element()
            });

        // The selection page shows the same pixels the exporter writes: a fresh
        // 300 DPI render of this selection rather than the grid thumbnail.
        let detail_image: AnyElement = match self.detail_render(id) {
            Some(render) => img(ImageSource::Render(render))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(theme.muted)
                .child("Rendering the selection at 300 DPI...")
                .into_any_element(),
        };
        let active_zone_drag = self
            .selection_pan
            .map(|pan| pan.crop_id)
            .or_else(|| self.selection_resize.map(|resize| resize.crop_id))
            .is_some_and(|crop_id| crop_id == id);
        let transformed =
            !transform.quarter_turns.is_multiple_of(4) || transform.tilt_degrees.abs() >= 0.01;
        let thumbnail: AnyElement = match page_context {
            Some(context) if active_zone_drag && !transformed => context,
            Some(context) => div()
                .relative()
                .size_full()
                .child(context)
                .child(detail_image)
                .into_any_element(),
            None => detail_image,
        };

        let zoom_fraction = ((transform.zoom - MIN_ZOOM) / (MAX_ZOOM - MIN_ZOOM)).clamp(0.0, 1.0);
        let tilt_fraction = ((transform.tilt_degrees + 180.0) / 360.0).clamp(0.0, 1.0);
        let zoom_slider = slider_track(self.zoom_slider_bounds.clone(), zoom_fraction, *theme);
        let tilt_slider = slider_track(self.tilt_slider_bounds.clone(), tilt_fraction, *theme);

        let zone_card = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_3()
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
                            .w(px(72.0))
                            .text_xs()
                            .text_color(theme.muted)
                            .child("Zoom"),
                    )
                    .child(
                        div()
                            .w(px(64.0))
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

        let viewer_bounds = self.selection_viewer_bounds.clone();
        let hovered_handle = self
            .selection_handle_hover
            .filter(|_| self.open_selection == Some(id));
        let viewer_cursor = if self.selection_pan.is_some() {
            CursorStyle::ClosedHand
        } else if let Some(handle) = self
            .selection_resize
            .map(|resize| resize.handle)
            .or(hovered_handle)
        {
            handle.cursor()
        } else {
            CursorStyle::OpenHand
        };
        let handles = viewer_aspect.map(|aspect| {
            let color = theme.accent;
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let image_bounds = contained_bounds(bounds, aspect);
                    window.paint_quad(outline(image_bounds, color, BorderStyle::Solid));
                    paint_selection_handles(window, image_bounds, color);
                },
            )
            .size_full()
            .absolute()
            .inset_0()
            .into_any_element()
        });

        let transformations_card =
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_3()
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
                                .w(px(72.0))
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
                                .w(px(72.0))
                                .text_xs()
                                .text_color(theme.muted)
                                .child("Angle"),
                        )
                        .child(
                            div()
                                .w(px(64.0))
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
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .bg(theme.panel_bg)
                    .border_b_1()
                    .border_color(theme.border)
                    .text_color(theme.text)
                    .child(
                        action_button("← Back", true, theme)
                            .id("close-selection-page")
                            .on_click(cx.listener(|this, _, _, cx| this.close_selection_page(cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(document_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .child(format!("Page {}", page + 1)),
                            ),
                    )
                    .child(div().flex_1())
                    .child(
                        action_button("Show page", !self.busy, theme)
                            .id("selection-show-page")
                            .when(!self.busy, |button| {
                                button.on_click(cx.listener(move |this, _, _, cx| {
                                    this.reveal_crop_page(document_id, page, cx)
                                }))
                            }),
                    )
                    .child(
                        action_button("Remove", !self.busy, theme)
                            .id("selection-remove")
                            .when(!self.busy, |button| {
                                button.on_click(
                                    cx.listener(move |this, _, _, cx| this.remove_crop(id, cx)),
                                )
                            }),
                    )
                    .child(self.render_save_button(theme, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .bg(theme.viewer_bg)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .rounded_md()
                            .bg(theme.viewer_bg)
                            .cursor(viewer_cursor)
                            .on_children_prepainted(move |bounds, _, _| {
                                if let Some(bounds) = bounds.first() {
                                    *viewer_bounds.borrow_mut() = Some(*bounds);
                                }
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                    this.begin_selection_view_drag(id, event.position, cx)
                                }),
                            )
                            .on_mouse_move(cx.listener(Self::on_selection_pan_move))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_selection_view_drag(cx)),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.finish_selection_view_drag(cx)),
                            )
                            .child(div().absolute().inset_0())
                            .child(thumbnail)
                            .children(handles),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap_3()
                            .child(zone_card)
                            .child(transformations_card),
                    ),
            )
    }
}
