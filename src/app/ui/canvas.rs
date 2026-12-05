use super::*;

impl CropScanApp {
    pub(super) fn render_canvas_context_menu(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.context_menu?;
        let crop = self.crops.iter().find(|crop| crop.id == menu.crop_id)?;
        let crop_id = crop.id;
        let buffer_index = crop.buffer;
        let buffer_name = self
            .buffers
            .get(buffer_index)
            .map(|buffer| buffer.name.clone())
            .unwrap_or_else(|| "Buffer".into());
        let page = crop.page + 1;

        const MENU_WIDTH: f32 = 240.0;
        const MENU_HEIGHT: f32 = 116.0;
        const MARGIN: f32 = 8.0;
        let viewport = window.viewport_size();
        let x = menu
            .position
            .x
            .min(viewport.width - px(MENU_WIDTH + MARGIN))
            .max(px(MARGIN));
        let y = menu
            .position
            .y
            .min(viewport.height - px(MENU_HEIGHT + MARGIN))
            .max(px(MARGIN));

        let dismiss_left = cx.listener(|this, _, _, cx| {
            if this.context_menu.take().is_some() {
                cx.notify();
            }
        });
        let reopen_right = cx.listener(Self::on_page_right_mouse_down);
        let navigate = action_button("Navigate to selection", true, theme)
            .id("context-navigate-selection")
            .w_full()
            .justify_start()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.focus_selection(crop_id, cx);
            }));
        let delete = action_button("Delete selection", true, theme)
            .id("context-delete-selection")
            .w_full()
            .justify_start()
            .text_color(theme.error)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.remove_crop(crop_id, cx);
            }));

        let menu_element = div()
            .id("canvas-context-menu")
            .absolute()
            .left(x)
            .top(y)
            .w(px(MENU_WIDTH))
            .flex()
            .flex_col()
            .gap_1()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_color(theme.text)
            .shadow_lg()
            .occlude()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(buffer_color(buffer_index)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted)
                            .child(format!("{buffer_name} · Page {page}")),
                    ),
            )
            .child(div().h(px(1.0)).bg(theme.border))
            .child(navigate)
            .child(delete);

        Some(
            div()
                .id("canvas-context-menu-overlay")
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("canvas-context-menu-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, dismiss_left)
                        .on_mouse_down(MouseButton::Right, reopen_right),
                )
                .child(menu_element)
                .into_any_element(),
        )
    }

    pub(super) fn page_canvas(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(preview) = self.page_preview.as_ref() else {
            return div().into_any_element();
        };
        let Some(document_id) = self.current_document_id else {
            return div().into_any_element();
        };

        let aspect = self.current_page_aspect().unwrap_or(1.0);
        let source_aspect = self.current_source_aspect().unwrap_or(1.0);
        let page_rotation = self.page_rotation;
        let page_view = self.page_view_rect();
        let page_render = self
            .display_page_render()
            .unwrap_or_else(|| preview.render.clone());
        let active_resize = self.active_resize;
        let active_move = self.active_move;
        let resize_too_small = active_resize
            .map(|resize| {
                resize
                    .current
                    .is_too_small(preview.bitmap.width(), preview.bitmap.height())
            })
            .unwrap_or(false);
        let highlighted_crop = self
            .context_menu
            .map(|menu| menu.crop_id)
            .or_else(|| self.hover_handle.map(|(id, _)| id))
            .or_else(|| self.hover_rotate.map(|rotate| rotate.crop_id))
            .or(self.hover_crop)
            .or(self.open_selection);
        let hover_color = theme.accent;
        let crops = self
            .crops
            .iter()
            .filter(|crop| crop.document_id == document_id && crop.page == self.current_page)
            .map(|crop| {
                let highlighted = Some(crop.id) == highlighted_crop;
                let (rect, out_of_bounds, invalid) =
                    if let Some(moving) = active_move.filter(|moving| moving.crop_id == crop.id) {
                        (moving.current, moving.out_of_bounds, false)
                    } else if let Some(resize) =
                        active_resize.filter(|resize| resize.crop_id == crop.id)
                    {
                        (resize.current, resize.out_of_bounds, resize_too_small)
                    } else {
                        (crop.effective_rect(), false, false)
                    };
                let (display_rect, angle) = crop_display_rect(
                    rect,
                    crop.transform.tilt_degrees,
                    source_aspect,
                    page_rotation,
                );
                let node = self
                    .hover_handle
                    .filter(|(id, _)| *id == crop.id)
                    .map(|(_, handle)| handle);
                let rotate_corner = self
                    .hover_rotate
                    .filter(|rotate| rotate.crop_id == crop.id)
                    .map(|rotate| rotate.corner);
                (
                    display_rect,
                    angle,
                    crop.buffer,
                    out_of_bounds,
                    invalid,
                    highlighted,
                    node,
                    rotate_corner,
                )
            })
            .collect::<Vec<_>>();

        let drag_rect = self.pending_drag.map(|drag| {
            let rect = NormRect::from_points(drag.start, drag.current);
            let (display_rect, angle) = crop_display_rect(rect, 0.0, source_aspect, page_rotation);
            (display_rect, angle, drag.out_of_bounds)
        });

        let bounds_cell = self.canvas_bounds.clone();
        let canvas_element = canvas(
            move |bounds, _, _| {
                *bounds_cell.borrow_mut() = Some(bounds);
            },
            move |bounds, _, window, _| {
                let image_bounds = page_view_bounds(bounds, aspect, page_view);
                let _ = window.paint_image(
                    image_bounds,
                    image_bounds,
                    Corners::default(),
                    page_render.clone(),
                    0,
                    false,
                );

                for (
                    rect,
                    angle,
                    buffer_index,
                    out_of_bounds,
                    invalid,
                    highlighted,
                    node,
                    rotate_corner,
                ) in &crops
                {
                    let crop_bounds = norm_to_bounds(image_bounds, *rect);
                    let color = if *out_of_bounds {
                        color(0x9ca3af)
                    } else if *invalid {
                        color(0xef4444)
                    } else if *highlighted {
                        hover_color
                    } else {
                        buffer_color(*buffer_index)
                    };
                    let fill_opacity = if *out_of_bounds {
                        0.32
                    } else if *highlighted {
                        0.2
                    } else {
                        0.12
                    };
                    paint_rotated_rect(
                        window,
                        crop_bounds,
                        *angle,
                        color,
                        fill_opacity,
                        if *highlighted { 1.0 } else { 0.9 },
                    );
                    paint_crop_handles(window, crop_bounds, *angle, color, *node, *rotate_corner);
                }

                if let Some((rect, angle, out_of_bounds)) = drag_rect {
                    let crop_bounds = norm_to_bounds(image_bounds, rect);
                    let color = if out_of_bounds {
                        color(0x9ca3af)
                    } else {
                        color(0x60a5fa)
                    };
                    let fill_opacity = if out_of_bounds { 0.32 } else { 0.22 };
                    paint_rotated_rect(window, crop_bounds, angle, color, fill_opacity, 1.0);
                }
            },
        )
        .size_full();

        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .cursor(self.page_cursor())
            .child(canvas_element)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_page_mouse_down))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(Self::on_page_right_mouse_down),
            )
            .on_mouse_move(cx.listener(Self::on_page_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_page_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_page_mouse_up_out))
            .on_scroll(cx.listener(Self::on_page_scroll))
            .on_pinch(cx.listener(Self::on_page_pinch))
            .into_any_element()
    }
}
