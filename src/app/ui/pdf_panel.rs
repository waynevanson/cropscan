use super::*;

impl CropScanApp {
    pub(super) fn render_pdfs_accordion(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let import = action_button("Import...", !self.busy, theme)
            .id("import-pdf")
            .when(!self.busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.pick_pdfs(cx)))
            })
            .into_any_element();
        let header = accordion_header(
            "toggle-pdf-files",
            "PDF FILES",
            self.pdf_files_expanded,
            theme,
            Some(import),
            cx.listener(|this, _, _, cx| {
                this.pdf_files_expanded = !this.pdf_files_expanded;
                cx.notify();
            }),
        );

        let section = div().flex().flex_col().gap_2().child(header);
        if !self.pdf_files_expanded {
            return section;
        }

        let max_page_digits = self
            .documents
            .iter()
            .map(|document| document.page_sizes.len().max(1).to_string().len())
            .max()
            .unwrap_or(1);
        let page_font_size = window.rem_size() * 0.75;
        let page_font_id = window.text_system().resolve_font(&gpui::Font::default());
        let number_width = window
            .text_system()
            .ch_advance(page_font_id, page_font_size)
            .unwrap_or(px(7.0))
            * max_page_digits as f32;

        let mut document_rows = Vec::new();
        for (index, document) in self.documents.iter().enumerate() {
            let document_id = document.id;
            let selected = self.current_document_id == Some(document_id);
            let color = buffer_color(index);
            let page_count = document.page_sizes.len().max(1);
            let current_page = self.document_page(document_id).min(page_count - 1);
            let name = document.name.clone();
            let can_previous = current_page > 0;
            let can_next = current_page + 1 < page_count;
            let show_nav = selected || self.hovered_document == Some(document_id);

            let previous =
                icon_button("<", can_previous, theme).id(("previous-document-page", document_id));
            let previous = if can_previous {
                previous.on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_document_page(document_id, current_page - 1, cx)
                }))
            } else {
                previous
            };

            let next = icon_button(">", can_next, theme).id(("next-document-page", document_id));
            let next = if can_next {
                next.on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_document_page(document_id, current_page + 1, cx)
                }))
            } else {
                next
            };

            let remove = icon_button("x", !self.busy, theme).id(("remove-document", document_id));
            let remove = if self.busy {
                remove
            } else {
                remove.on_click(
                    cx.listener(move |this, _, _, cx| this.remove_document(document_id, cx)),
                )
            };

            let row =
                div()
                    .id(("document-row", document_id))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .border_1()
                    .border_color(if selected {
                        color.opacity(0.8)
                    } else {
                        theme.border
                    })
                    .bg(if selected {
                        color.opacity(0.08)
                    } else {
                        theme.subtle_bg
                    })
                    .on_hover(cx.listener(move |this, hovered, _, cx| {
                        let next = if *hovered {
                            Some(document_id)
                        } else if this.hovered_document == Some(document_id) {
                            None
                        } else {
                            this.hovered_document
                        };
                        if next != this.hovered_document {
                            this.hovered_document = next;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .id(("select-document", document_id))
                            .flex()
                            .items_center()
                            .gap_2()
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.select_document(document_id, cx)
                            }))
                            .child(div().w(px(9.0)).h(px(9.0)).rounded_full().bg(color))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            ),
                    )
                    .when(show_nav, |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(previous)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .text_xs()
                                        .child(
                                            div()
                                                .w(number_width)
                                                .text_right()
                                                .text_color(theme.text)
                                                .child(format!("{}", current_page + 1)),
                                        )
                                        .child(div().text_color(theme.muted).child("/"))
                                        .child(
                                            div()
                                                .w(number_width)
                                                .text_right()
                                                .text_color(theme.muted)
                                                .child(format!("{page_count}")),
                                        ),
                                )
                                .child(next),
                        )
                    })
                    .when(selected, |row| row.child(remove))
                    .into_any_element();
            document_rows.push(row);
        }

        let body = div()
            .id("pdf-files-scroll")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(self.accordion_height(AccordionKind::PdfFiles)))
            .overflow_y_scroll()
            .pr_1();
        let body = if document_rows.is_empty() {
            body.child(empty_panel("No PDFs imported yet.", theme))
        } else {
            body.children(document_rows)
        };
        section
            .child(body)
            .child(self.render_accordion_resizer(AccordionKind::PdfFiles, theme, cx))
    }
}
