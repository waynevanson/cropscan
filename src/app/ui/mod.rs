mod buffer_page;
mod buffer_panel;
mod canvas;
mod main;
mod pdf_panel;
mod project_panel;
mod selection_page;
mod sidebar;
mod titlebar;
mod widgets;

use super::*;
use widgets::*;

impl Render for CropScanApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.normalize_view();
        self.sync_preview_scale(window, cx);
        let theme = Theme::from_appearance(window.appearance());
        let title = self.window_title();
        if self.last_title.as_deref() != Some(title.as_str()) {
            window.set_window_title(&title);
            self.last_title = Some(title);
        }

        let sidebar = self.render_sidebar(&theme, window, cx);
        let main = self.render_main(&theme, cx);
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .child(sidebar)
            .child(main);

        let root: AnyElement = match window.window_decorations() {
            Decorations::Server => div()
                .size_full()
                .flex()
                .flex_row()
                .bg(theme.page_bg)
                .child(body)
                .into_any_element(),
            Decorations::Client { .. } => {
                let titlebar = self.render_client_titlebar(window, &theme);
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(theme.page_bg)
                    .child(titlebar)
                    .child(body)
                    .children(client_resize_handles())
                    .into_any_element()
            }
        };

        let overlay: Option<AnyElement> = if self.sidebar_resize_start.is_some() {
            Some(
                div()
                    .id("sidebar-resize-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_sidebar_resize_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_sidebar_resize(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.selection_pan.is_some() {
            Some(
                div()
                    .id("selection-pan-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ClosedHand)
                    .on_mouse_move(cx.listener(Self::on_selection_pan_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_pan(cx)),
                    )
                    .into_any_element(),
            )
        } else if let Some(resize) = self.selection_resize {
            Some(
                div()
                    .id("selection-resize-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(resize.handle.cursor())
                    .on_mouse_move(cx.listener(Self::on_selection_pan_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_selection_resize(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.tilt_drag_crop.is_some() {
            Some(
                div()
                    .id("tilt-drag-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_tilt_drag_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_tilt_drag(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.zoom_drag_crop.is_some() {
            Some(
                div()
                    .id("zoom-drag-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(Self::on_zoom_drag_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_zoom_drag(cx)),
                    )
                    .into_any_element(),
            )
        } else if self.accordion_resize.is_some() {
            Some(
                div()
                    .id("accordion-resize-overlay")
                    .absolute()
                    .inset_0()
                    .cursor(CursorStyle::ResizeUpDown)
                    .on_mouse_move(cx.listener(Self::on_accordion_resize_move))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
                    )
                    .into_any_element(),
            )
        } else {
            None
        };

        let context_menu = self.render_canvas_context_menu(&theme, window, cx);
        if overlay.is_some() || context_menu.is_some() {
            let mut container = div().relative().size_full().child(root);
            if let Some(overlay) = overlay {
                container = container.child(overlay);
            }
            if let Some(context_menu) = context_menu {
                container = container.child(context_menu);
            }
            container.into_any_element()
        } else {
            root
        }
    }
}
