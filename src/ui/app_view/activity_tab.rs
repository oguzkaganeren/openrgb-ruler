use super::*;

impl AppView {
    pub(super) fn render_activity_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let all_entries = self.store.read(cx).activity.clone();
        let total = all_entries.len();
        let has_entries = total > 0;
        let query = self.search_query.trim().to_lowercase();

        let entries: Vec<_> = if query.is_empty() {
            all_entries
        } else {
            all_entries
                .into_iter()
                .filter(|e| {
                    format!(
                        "{} {} {} {}",
                        e.rule_name,
                        e.trigger_label,
                        e.action_label,
                        e.error.as_deref().unwrap_or("")
                    )
                    .to_lowercase()
                    .contains(&query)
                })
                .collect()
        };

        v_flex()
            .id("activity-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .px_7()
            .py_6()
            .gap_5()
            .child(
                h_flex()
                    .justify_between()
                    .items_end()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(px(24.))
                                    .font_bold()
                                    .text_color(p.text)
                                    .child("Activity"),
                            )
                            .child(div().text_xs().text_color(p.text_muted).child(if total == 0 {
                                "Recent rule executions and manual actions".to_string()
                            } else {
                                format!(
                                    "{total} event{} recorded",
                                    if total == 1 { "" } else { "s" }
                                )
                            })),
                    )
                    .child(
                        Button::new("clear-log-btn")
                            .outline()
                            .small()
                            .icon(IconName::Trash)
                            .label("Clear")
                            .disabled(!has_entries)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.clear_activity(cx));
                                push_toast(window, "Activity log cleared", false, cx);
                            })),
                    ),
            )
            .child(if !has_entries {
                div()
                    .flex_1()
                    .flex()
                    .pt_4()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Activity).large()),
                                )
                                .title(EmptyTitle::new().child("No activity yet"))
                                .description(EmptyDescription::new().child(
                                    "Background watchers are active. Events will appear here as rules fire.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else if entries.is_empty() {
                div()
                    .text_xs()
                    .text_color(p.text_muted)
                    .py_6()
                    .child("No events match your search.")
                    .into_any_element()
            } else {
                // Kopuz Library-style clean columnar table
                v_flex()
                    .rounded(px(12.))
                    .bg(p.surface)
                    .border_1()
                    .border_color(p.border)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .px_4()
                            .py_2p5()
                            .border_b_1()
                            .border_color(p.border)
                            .bg(p.surface_subtle.opacity(0.65))
                            .child(div().w(px(210.)).child(micro_label("Rule", p.text_dim)))
                            .child(div().flex_1().min_w_0().child(micro_label("Trigger", p.text_dim)))
                            .child(div().flex_1().min_w_0().child(micro_label("Action", p.text_dim)))
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex()
                                    .justify_end()
                                    .child(micro_label("Time", p.text_dim)),
                            ),
                    )
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        let is_err = entry.error.is_some();
                        v_flex()
                            .id(("act-row", idx))
                            .when(idx > 0, |this| this.border_t_1().border_color(p.border))
                            .px_4()
                            .py_3()
                            .gap_1p5()
                            .hover(move |s| s.bg(p.surface_hover))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_3()
                                    .min_w_0()
                                    .child(
                                        h_flex()
                                            .w(px(210.))
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap_2p5()
                                            .min_w_0()
                                            .child(
                                                div().size(px(7.)).flex_shrink_0().rounded_full().bg(
                                                    if is_err { p.danger } else { p.success },
                                                ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .truncate()
                                                    .text_color(p.text)
                                                    .child(entry.rule_name),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .truncate()
                                            .text_color(p.text_muted)
                                            .child(entry.trigger_label),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .truncate()
                                            .font_medium()
                                            .text_color(p.text.opacity(0.88))
                                            .child(entry.action_label),
                                    )
                                    .child(
                                        div()
                                            .w(px(64.))
                                            .flex_shrink_0()
                                            .flex()
                                            .justify_end()
                                            .text_size(px(11.))
                                            .text_color(p.text_dim)
                                            .child(entry.timestamp),
                                    ),
                            )
                            .when_some(entry.error, |this, err| {
                                this.child(
                                    div()
                                        .ml_4()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(px(6.))
                                        .bg(p.danger.opacity(0.10))
                                        .border_1()
                                        .border_color(p.danger.opacity(0.28))
                                        .text_xs()
                                        .text_color(p.danger)
                                        .child(err),
                                )
                            })
                    }))
                    .into_any_element()
            })
    }
}
