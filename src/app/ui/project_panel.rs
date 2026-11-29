use super::*;

impl CropScanApp {
    pub(super) fn render_project_output_accordion(
        &self,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let project_name = self
            .project_dir
            .as_ref()
            .and_then(|path| path.file_name())
            .and_then(|name| name.to_str())
            .unwrap_or("Unsaved project")
            .to_string();
        let project_hint = self
            .project_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| {
                "Use Save as... to choose a folder. Changes then save automatically.".into()
            });
        let dirty_label = if self.project_dir.is_none() {
            if self.documents.is_empty() {
                "No folder"
            } else {
                "Choose a folder"
            }
        } else if self.busy || self.saving_project {
            "Saving..."
        } else if self.dirty {
            "Auto-save failed"
        } else {
            "Auto-saved"
        };
        let output_text = self
            .save_dir
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "No output folder selected yet.".into());

        let header = accordion_header(
            "toggle-project-output",
            "PROJECT & OUTPUT",
            self.project_output_expanded,
            theme,
            None,
            cx.listener(|this, _, _, cx| {
                this.project_output_expanded = !this.project_output_expanded;
                cx.notify();
            }),
        );

        let mut section = div().flex().flex_col().gap_2().child(header);
        if self.project_output_expanded {
            section = section.child(
                div()
                    .id("project-output-scroll")
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.panel_bg)
                    .max_h(px(self.accordion_height(AccordionKind::ProjectOutput)))
                    .overflow_y_scroll()
                    .pr_1()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .min_w_0()
                                            .truncate()
                                            .child(project_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted)
                                            .whitespace_nowrap()
                                            .child(dirty_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(project_hint),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        action_button("Undo", !self.busy && self.can_undo(), theme)
                                            .id("undo-project")
                                            .when(!self.busy && self.can_undo(), |button| {
                                                button.on_click(
                                                    cx.listener(|this, _, _, cx| this.undo(cx)),
                                                )
                                            }),
                                    )
                                    .child(
                                        action_button("Redo", !self.busy && self.can_redo(), theme)
                                            .id("redo-project")
                                            .when(!self.busy && self.can_redo(), |button| {
                                                button.on_click(
                                                    cx.listener(|this, _, _, cx| this.redo(cx)),
                                                )
                                            }),
                                    )
                                    .child(
                                        action_button("Save as...", !self.busy, theme)
                                            .id("save-project-as")
                                            .when(!self.busy, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_save_project_as(cx)
                                                }))
                                            }),
                                    )
                                    .child(
                                        action_button("Open...", !self.busy, theme)
                                            .id("open-project")
                                            .when(!self.busy, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_open_project(cx)
                                                }))
                                            }),
                                    ),
                            ),
                    )
                    .child(div().h(px(1.0)).w_full().bg(theme.border))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(section_label("OUTPUT FOLDER", theme))
                                    .child(
                                        action_button(
                                            "Open folder",
                                            self.save_dir.is_some(),
                                            theme,
                                        )
                                        .id("open-output-dir")
                                        .when(
                                            self.save_dir.is_some(),
                                            |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(dir) = &this.save_dir {
                                                        let _ = std::fs::create_dir_all(dir);
                                                        cx.reveal_path(dir);
                                                    }
                                                }))
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted)
                                    .truncate()
                                    .child(output_text),
                            )
                            .child(
                                action_button("Choose folder...", !self.busy, theme)
                                    .id("choose-output-dir")
                                    .when(!self.busy, |button| {
                                        button.on_click(
                                            cx.listener(|this, _, _, cx| this.pick_save_dir(cx)),
                                        )
                                    }),
                            ),
                    ),
            );
            section = section.child(self.render_accordion_resizer(
                AccordionKind::ProjectOutput,
                theme,
                cx,
            ));
        }
        section
    }
}
