use super::*;

impl CropScanApp {
    pub(super) fn render_pdfs_accordion(
        &self,
        theme: &Theme,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let import = action_button("Import...", !self.busy, theme)
            .id("import-pdf")
            .when(!self.busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.pick_pdfs(cx)))
            })
            .into_any_element();

        let selected_document = self.current_document_id.and_then(|id| {
            self.documents
                .iter()
                .enumerate()
                .find(|(_, document)| document.id == id)
        });
        let selected_name = selected_document
            .map(|(_, document)| document.name.clone())
            .unwrap_or_else(|| "Select PDF".to_string());
        let selected_color = selected_document
            .map(|(index, _)| buffer_color(index))
            .unwrap_or(theme.muted);
        let dropdown_bounds = self.pdf_dropdown_bounds.clone();
        let dropdown = div()
            .id("pdf-file-dropdown-trigger")
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .max_w(px(170.0))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_xs()
            .text_color(theme.text)
            .cursor_pointer()
            .hover(move |style| style.bg(theme.hover))
            .on_click(cx.listener(|this, _, _, cx| {
                this.pdf_dropdown_open = !this.pdf_dropdown_open;
                cx.notify();
            }))
            .child(
                div()
                    .w(px(8.0))
                    .h(px(8.0))
                    .rounded_full()
                    .bg(selected_color),
            )
            .child(div().flex_1().min_w_0().truncate().child(selected_name))
            .child(div().text_color(theme.muted).child("▾"))
            .child(
                canvas(
                    move |bounds, _, _| {
                        *dropdown_bounds.borrow_mut() = Some(bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element();

        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .min_w_0()
            .child(dropdown)
            .child(import)
            .into_any_element();
        let header = accordion_header(
            "toggle-pdf-files",
            "PDF FILES",
            self.pdf_files_expanded,
            theme,
            Some(actions),
            cx.listener(|this, _, _, cx| {
                this.pdf_files_expanded = !this.pdf_files_expanded;
                cx.notify();
            }),
        );

        let section = div().flex().flex_col().gap_2().child(header);
        if !self.pdf_files_expanded {
            return section;
        }

        let Some(document) = self.active_document() else {
            return section
                .child(empty_panel("No PDFs imported yet.", theme))
                .child(self.render_accordion_resizer(AccordionKind::PdfFiles, theme, cx));
        };
        let document_id = document.id;
        let page_count = document.page_sizes.len();

        let page_tiles = (0..page_count)
            .map(|page| {
                let selected = page == self.current_page;
                let thumbnail = self.page_thumbnails.get(&(document_id, page)).cloned();
                let image: AnyElement = match thumbnail {
                    Some(render) => img(ImageSource::Render(render))
                        .w(px(76.0))
                        .h(px(76.0))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .w(px(76.0))
                        .h(px(76.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(format!("{}", page + 1))
                        .into_any_element(),
                };

                let tile = div()
                    .id(format!("pdf-page-{document_id}-{page}"))
                    .relative()
                    .w(px(88.0))
                    .h(px(88.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(theme.subtle_bg)
                    .border_2()
                    .border_color(if selected { theme.accent } else { theme.border })
                    .cursor_pointer()
                    .hover(move |style| style.border_color(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to_document_page(document_id, page, cx)
                    }))
                    .child(image);

                let tile = if self.page_thumbnails.contains_key(&(document_id, page)) {
                    tile.child(
                        div()
                            .absolute()
                            .right(px(3.0))
                            .bottom(px(2.0))
                            .px_1()
                            .rounded_md()
                            .bg(theme.panel_bg)
                            .text_xs()
                            .text_color(theme.text)
                            .child(format!("{}", page + 1)),
                    )
                } else {
                    tile
                };

                tile.into_any_element()
            })
            .collect::<Vec<_>>();

        section
            .child(
                div()
                    .id("pdf-pages-scroll")
                    .max_h(px(self.accordion_height(AccordionKind::PdfFiles)))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .w_full()
                            .children(page_tiles),
                    ),
            )
            .child(self.render_accordion_resizer(AccordionKind::PdfFiles, theme, cx))
    }

    pub(super) fn render_pdf_dropdown(
        &self,
        theme: &Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.pdf_dropdown_open {
            return None;
        }

        const MENU_WIDTH: f32 = 280.0;
        const MENU_MAX_HEIGHT: f32 = 320.0;
        const MARGIN: f32 = 8.0;

        let viewport = window.viewport_size();
        let bounds = *self.pdf_dropdown_bounds.borrow();
        let left = px(bounds.map_or(MARGIN, |bounds| bounds.left().as_f32()))
            .min(viewport.width - px(MENU_WIDTH + MARGIN))
            .max(px(MARGIN));
        let top = px(bounds.map_or(MARGIN, |bounds| bounds.bottom().as_f32() + 4.0))
            .min(viewport.height - px(MENU_MAX_HEIGHT + MARGIN))
            .max(px(MARGIN));

        let mut options = Vec::new();
        for (index, document) in self.documents.iter().enumerate() {
            let document_id = document.id;
            let selected = self.current_document_id == Some(document_id);
            let color = buffer_color(index);
            let name = document.name.clone();
            let page_count = document.page_sizes.len();

            let remove = icon_button("x", !self.busy, theme).id(("remove-document", document_id));
            let remove = if self.busy {
                remove
            } else {
                remove.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.pdf_dropdown_open = false;
                    this.remove_document(document_id, cx);
                }))
            };

            let row = div()
                .id(("pdf-dropdown-option", document_id))
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .when(selected, |row| row.bg(color.opacity(0.1)))
                .hover(move |style| style.bg(theme.hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.pdf_dropdown_open = false;
                    this.select_document(document_id, cx);
                    cx.notify();
                }))
                .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(color))
                .child(div().flex_1().min_w_0().truncate().text_sm().child(name))
                .when(selected, |row| {
                    row.child(div().text_xs().text_color(theme.accent).child("✓"))
                })
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted)
                        .child(format!("{page_count}")),
                )
                .child(remove)
                .into_any_element();
            options.push(row);
        }

        let body = if options.is_empty() {
            empty_panel("No PDFs imported yet.", theme).into_any_element()
        } else {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .children(options)
                .into_any_element()
        };
        let menu = div()
            .id("pdf-dropdown-menu")
            .absolute()
            .left(left)
            .top(top)
            .w(px(MENU_WIDTH))
            .max_h(px(MENU_MAX_HEIGHT))
            .overflow_y_scroll()
            .p_1()
            .rounded_md()
            .border_1()
            .border_color(theme.border)
            .bg(theme.panel_bg)
            .text_color(theme.text)
            .shadow_lg()
            .occlude()
            .child(body);

        Some(
            div()
                .id("pdf-dropdown-overlay")
                .absolute()
                .inset_0()
                .child(
                    div()
                        .id("pdf-dropdown-backdrop")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                if this.pdf_dropdown_open {
                                    this.pdf_dropdown_open = false;
                                    cx.notify();
                                }
                            }),
                        ),
                )
                .child(menu)
                .into_any_element(),
        )
    }
}
