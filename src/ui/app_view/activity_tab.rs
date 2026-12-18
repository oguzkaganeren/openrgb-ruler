use super::*;

impl AppView {
    pub(super) fn render_activity_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let entries = self.store.read(cx).activity.clone();
        let has_entries = !entries.is_empty();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Live Activity Log"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Real-time record of triggered rules, manual runs, and OpenRGB execution results."),
                            ),
                    )
                    .child(
                        Button::new("clear-log-btn")
                            .outline()
                            .small()
                            .icon(IconName::Trash)
                            .label("Clear Log")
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
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Activity).large()),
                                )
                                .title(EmptyTitle::new().child("No rule executions recorded yet"))
                                .description(EmptyDescription::new().child(
                                    "Background DBus, process, idle, and schedule watchers are active. Events will appear here as rules fire.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("activity-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2()
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        let is_err = entry.error.is_some();
                        v_flex()
                            .id(("act-row", idx))
                            .gap_1p5()
                            .p_3()
                            .rounded(theme.radius_tokens().lg)
                            .bg(theme.secondary.opacity(0.28))
                            .border_1()
                            .border_color(if is_err {
                                theme.danger.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .min_w_0()
                                            .flex_1()
                                            .child(div().size(px(8.)).rounded_full().bg(
                                                if is_err { theme.danger } else { theme.success },
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(entry.timestamp),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .truncate()
                                                    .text_color(theme.foreground)
                                                    .child(entry.rule_name),
                                            ),
                                    )
                                    .child(if is_err {
                                        Tag::danger().outline().xsmall().child("Failed")
                                    } else {
                                        Tag::success().outline().xsmall().child("Executed")
                                    }),
                            )
                            .child(
                                h_flex()
                                    .pl_4()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(entry.trigger_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("→"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(theme.foreground)
                                            .child(entry.action_label),
                                    ),
                            )
                            .when_some(entry.error, |this, err| {
                                this.child(
                                    div()
                                        .ml_4()
                                        .p_2()
                                        .rounded(theme.radius_tokens().sm)
                                        .bg(theme.danger.opacity(0.12))
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child(err),
                                )
                            })
                    }))
                    .into_any_element()
            })
    }
}
