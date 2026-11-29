use super::*;

impl CropScanApp {
    fn crop_in_buffer_scope(&self, crop: &Crop) -> bool {
        match self.buffer_scope {
            BufferScope::All => true,
            BufferScope::Document => self.current_document_id == Some(crop.document_id),
            BufferScope::Page => {
                self.current_document_id == Some(crop.document_id) && self.current_page == crop.page
            }
        }
    }

    pub(super) fn render_buffer_page(
        &self,
        index: usize,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.buffers.get(index).is_none() {
            return div();
        }

        let crops = self.ordered_crops();
        let buffer_count = crops.iter().filter(|crop| crop.buffer == index).count();
        let tiles = crops
            .into_iter()
            .filter(|crop| crop.buffer == index && self.crop_in_buffer_scope(crop))
            .map(|crop| {
                let id = crop.id;
                let viewing = self.open_selection == Some(id);
                let thumbnail: AnyElement = match self.thumbnails.get(&id).cloned() {
                    Some(thumb) => img(ImageSource::Render(thumb))
                        .w(px(204.0))
                        .h(px(164.0))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => div()
                        .w(px(204.0))
                        .h(px(164.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(theme.muted)
                        .child("Rendering thumbnail...")
                        .into_any_element(),
                };

                div()
                    .id(("buffer-tile", id))
                    .w(px(220.0))
                    .h(px(180.0))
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

        let content: AnyElement = if tiles.is_empty() {
            let (title, hint) = if buffer_count == 0 {
                (
                    "No selections in this buffer yet",
                    "Draw a rectangle on a PDF page to add one.",
                )
            } else {
                (
                    "No selections match this filter",
                    "Use the filter button to show more PDFs or pages.",
                )
            };
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .p_6()
                .text_color(theme.muted)
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(div().text_xs().child(hint))
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(tiles)
                .into_any_element()
        };

        let filter = action_button(format!("Show: {}", self.buffer_scope.label()), true, theme)
            .id("buffer-scope-toggle")
            .on_click(cx.listener(|this, _, _, cx| {
                this.buffer_scope = this.buffer_scope.next();
                this.status = format!("Buffer filter: {}.", this.buffer_scope.label());
                cx.notify();
            }));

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
                    .justify_end()
                    .px_4()
                    .pt_4()
                    .child(filter),
            )
            .child(
                div().flex_1().min_h_0().px_4().pb_4().child(
                    div()
                        .id(("buffer-page-scroll", index))
                        .size_full()
                        .overflow_y_scroll()
                        .child(content),
                ),
            )
    }
}
