use super::*;

impl CropScanApp {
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
        let tiles = crops
            .into_iter()
            .filter(|crop| crop.buffer == index)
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
                    .on_click(cx.listener(move |this, _, _, cx| this.focus_selection(id, cx)))
                    .child(thumbnail)
                    .into_any_element()
            })
            .collect::<Vec<_>>();

        let content: AnyElement = if tiles.is_empty() {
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
                        .child("No selections for this PDF in this buffer yet"),
                )
                .child(
                    div()
                        .text_xs()
                        .child("Draw a rectangle on a page to add one."),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .children(tiles)
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(theme.page_bg)
            .child(
                div().flex_1().min_h_0().p_4().child(
                    div()
                        .id(("buffer-page-scroll", index))
                        .size_full()
                        .overflow_y_scroll()
                        .child(content),
                ),
            )
    }
}
