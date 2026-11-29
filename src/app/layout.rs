use super::*;

impl CropScanApp {
    pub(super) fn start_sidebar_resize(
        &mut self,
        event: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_resize_start = Some((event.position.x.as_f32(), self.sidebar_width));
        self.status = "Drag to resize the sidebar.".into();
        cx.notify();
    }

    pub(super) fn on_sidebar_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((start_x, start_width)) = self.sidebar_resize_start else {
            return;
        };
        let viewport_width = window.viewport_size().width.as_f32();
        let max_width =
            (viewport_width - MIN_MAIN_WIDTH).clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        let width =
            (start_width + event.position.x.as_f32() - start_x).clamp(MIN_SIDEBAR_WIDTH, max_width);
        if (self.sidebar_width - width).abs() > 0.1 {
            self.sidebar_width = width;
            cx.notify();
        }
    }

    pub(super) fn finish_sidebar_resize(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_resize_start.take().is_some() {
            self.status = format!("Sidebar width: {:.0} px.", self.sidebar_width);
            cx.notify();
        }
    }

    pub(super) fn accordion_height(&self, kind: AccordionKind) -> f32 {
        self.accordion_heights[kind.index()]
    }

    pub(super) fn start_accordion_resize(
        &mut self,
        kind: AccordionKind,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.accordion_resize = Some(AccordionResize {
            kind,
            start_y: position.y.as_f32(),
            start_height: self.accordion_height(kind),
        });
        cx.notify();
    }

    pub(super) fn on_accordion_resize_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = self.accordion_resize else {
            return;
        };
        let height = (resize.start_height + event.position.y.as_f32() - resize.start_y)
            .clamp(MIN_ACCORDION_HEIGHT, MAX_ACCORDION_HEIGHT);
        if (self.accordion_height(resize.kind) - height).abs() > 0.1 {
            self.accordion_heights[resize.kind.index()] = height;
            cx.notify();
        }
    }

    pub(super) fn finish_accordion_resize(&mut self, cx: &mut Context<Self>) {
        if self.accordion_resize.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_accordion_resizer(
        &self,
        kind: AccordionKind,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(("accordion-resize", kind.index()))
            .h(px(8.0))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor(CursorStyle::ResizeUpDown)
            .hover(move |style| style.bg(theme.accent.opacity(0.35)))
            .child(div().h(px(1.0)).w(px(40.0)).rounded_full().bg(theme.border))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.start_accordion_resize(kind, event.position, cx)
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.finish_accordion_resize(cx)),
            )
    }

    pub(super) fn remove_crop(&mut self, id: u64, cx: &mut Context<Self>) {
        self.crops.retain(|crop| crop.id != id);
        self.thumbnails.remove(&id);
        self.detail_cache.remove(id);
        if self.open_selection == Some(id) {
            self.detail_placeholder = None;
            self.go_back(cx);
        }
        self.status = "Removed the selection.".into();
        self.mark_dirty(cx);
    }
}
