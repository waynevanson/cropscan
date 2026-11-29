use super::*;

impl CropScanApp {
    pub(super) fn render_buffer_selections_accordion(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = action_button("Open", !self.busy, theme)
            .id("open-buffer")
            .when(!self.busy, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.open_buffer_page(0, cx)))
            })
            .into_any_element();
        let header = accordion_header(
            "toggle-buffer-selections",
            "BUFFER SELECTIONS",
            self.buffer_selections_expanded,
            theme,
            Some(open),
            cx.listener(|this, _, _, cx| {
                this.buffer_selections_expanded = !this.buffer_selections_expanded;
                cx.notify();
            }),
        );

        let mut section = div().flex().flex_col().gap_2().child(header);
        if !self.buffer_selections_expanded {
            return section;
        }

        let selection_count = self.crops.len();
        let selection_tiles = self
            .crops
            .iter()
            .map(|crop| {
                let id = crop.id;
                let viewing = self.open_selection == Some(id);
                let thumbnail: AnyElement = match self.thumbnails.get(&id).cloned() {
                    Some(thumb) => img(ImageSource::Render(thumb))
                        .w(px(76.0))
                        .h(px(76.0))
                        .object_fit(ObjectFit::Contain)
                        .rounded_md()
                        .into_any_element(),
                    None => div()
                        .w(px(76.0))
                        .h(px(76.0))
                        .rounded_md()
                        .bg(theme.subtle_bg)
                        .into_any_element(),
                };

                div()
                    .id(("sidebar-selection", id))
                    .w(px(88.0))
                    .h(px(88.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .rounded_md()
                    .bg(theme.subtle_bg)
                    .border_2()
                    .border_color(if viewing { theme.accent } else { theme.border })
                    .cursor_pointer()
                    .hover(move |style| style.border_color(theme.accent))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_selection_page(id, cx)))
                    .child(thumbnail)
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let selections: AnyElement = if selection_count == 0 {
            empty_panel(
                "Drag a rectangle on the page to add a crop to this buffer.",
                theme,
            )
            .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .w_full()
                .children(selection_tiles)
                .into_any_element()
        };

        section = section.child(
            div()
                .id("buffer-accordion-scroll")
                .flex()
                .flex_col()
                .gap_3()
                .max_h(px(self.accordion_height(AccordionKind::BufferSelections)))
                .overflow_y_scroll()
                .pr_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(section_label("SELECTIONS IN BUFFER", theme))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted)
                                .child(format!("{selection_count}")),
                        ),
                )
                .child(selections),
        );
        section.child(self.render_accordion_resizer(AccordionKind::BufferSelections, theme, cx))
    }

    pub(super) fn render_save_button(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let can_save = !self.busy && !self.crops.is_empty() && self.save_dir.is_some();
        let save_label = if self.busy {
            "Saving...".to_string()
        } else {
            format!("Save images ({})", self.crops.len())
        };
        action_button(save_label, can_save, theme)
            .id("save-all")
            .bg(if can_save {
                theme.accent
            } else {
                theme.disabled_bg
            })
            .border_color(if can_save { theme.accent } else { theme.border })
            .text_color(if can_save { gpui::white() } else { theme.muted })
            .when(can_save, |button| {
                button.on_click(cx.listener(|this, _, _, cx| this.start_save(cx)))
            })
    }
}
