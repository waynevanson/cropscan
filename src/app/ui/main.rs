use super::*;

impl CropScanApp {
    pub(super) fn render_main(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        if let Some(id) = self
            .open_selection
            .filter(|id| self.crops.iter().any(|crop| crop.id == *id))
        {
            return self.render_selection_page(id, theme, cx);
        }
        if let Some(index) = self.open_buffer.filter(|index| *index < self.buffers.len()) {
            return self.render_buffer_page(index, theme, cx);
        }
        if self.active_page_count().is_none() {
            return self.render_main_without_pages(theme, cx);
        }
        let document_name = self
            .active_document()
            .map(|document| document.name.clone())
            .unwrap_or_else(|| "PDF".to_string());

        let save = self.render_save_button(theme, cx);
        let back = (!self.view_history.is_empty()).then(|| {
            action_button("← Back", true, theme)
                .id("main-view-back")
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                .into_any_element()
        });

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
                    .children(back)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .truncate()
                            .child(document_name),
                    )
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(theme.muted).child(
                        "Drag to crop, drag handles to resize, drag inside to move. Shift snaps to edges.",
                    ))
                    .child(save),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(theme.viewer_bg)
                    .child(self.render_viewer(theme, cx)),
            )
    }

    pub(super) fn render_main_without_pages(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let save = self.render_save_button(theme, cx);
        let back = (!self.view_history.is_empty()).then(|| {
            action_button("← Back", true, theme)
                .id("main-view-back")
                .on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                .into_any_element()
        });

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
                    .children(back)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("No PDF open"),
                    )
                    .child(div().flex_1())
                    .child(save),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(theme.viewer_bg)
                    .child(self.render_viewer(theme, cx)),
            )
    }

    pub(super) fn render_viewer(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        if self.active_document().is_none() {
            let title = if self.project_dir.is_some() {
                "Import a scanned PDF to begin"
            } else {
                "Open a project or import scanned PDFs"
            };
            let subtitle = if self.project_dir.is_some() {
                "Every PDF you import is stored inside this project folder."
            } else {
                "Projects keep your imported PDFs, crops, and selection transformations together."
            };

            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .text_color(theme.viewer_text)
                .child(
                    div()
                        .text_xl()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.viewer_muted)
                        .child(subtitle),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            action_button("Import PDF...", !self.busy, theme)
                                .id("welcome-import-pdf")
                                .when(!self.busy, |button| {
                                    button
                                        .on_click(cx.listener(|this, _, _, cx| this.pick_pdfs(cx)))
                                }),
                        )
                        .child(
                            action_button("Open project...", !self.busy, theme)
                                .id("welcome-open-project")
                                .when(!self.busy, |button| {
                                    button.on_click(
                                        cx.listener(|this, _, _, cx| this.pick_open_project(cx)),
                                    )
                                }),
                        ),
                )
                .into_any_element();
        }

        if let Some(error) = &self.page_error {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .text_color(theme.viewer_text)
                .child(
                    div()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("Could not render this page"),
                )
                .child(div().text_sm().text_color(theme.error).child(error.clone()))
                .into_any_element();
        }

        if self.page_loading || self.page_preview.is_none() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .text_color(theme.viewer_muted)
                .child(format!("Rendering page {}...", self.current_page + 1))
                .into_any_element();
        }

        self.page_canvas(theme, cx)
    }
}
