use super::*;

impl RuleEditorView {
    pub(super) fn render_options_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let active_count = self.conditions.len()
            + usize::from(self.run_on_startup)
            + usize::from(self.stop_on_match)
            + usize::from(
                self.delay_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u64>()
                    .is_ok_and(|v| v > 0),
            )
            + usize::from(
                self.cooldown_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u64>()
                    .is_ok_and(|v| v > 0),
            );

        Collapsible::new()
            .open(self.advanced_open)
            .child(
                h_flex()
                    .id("editor-advanced-toggle")
                    .cursor_pointer()
                    .gap_1p5()
                    .items_center()
                    .py_0p5()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    }))
                    .child(
                        Icon::new(if self.advanced_open {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .xsmall()
                        .text_color(theme.muted_foreground),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.muted_foreground)
                            .child("Conditions & options"),
                    )
                    .when(active_count > 0 && !self.advanced_open, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground.opacity(0.8))
                                .child(format!("· {active_count} active")),
                        )
                    }),
            )
            .content(
                v_flex()
                    .pt_2p5()
                    .gap_3()
                    .child(
                v_flex()
                    .gap_2()
                    .p_3()
                    .rounded(theme.radius_tokens().md)
                    .bg(theme.secondary.opacity(0.14))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_medium()
                            .text_color(theme.foreground)
                            .child("Guard conditions (all must match)"),
                    )
                    .when(!self.conditions.is_empty(), |this| {
                        this.child(h_flex().flex_wrap().gap_1p5().children(
                            self.conditions.iter().enumerate().map(|(idx, cond)| {
                                Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(cond.label())
                                        .child(
                                            Button::new(("rm-cond", idx))
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Close)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if idx < this.conditions.len() {
                                                        this.conditions.remove(idx);
                                                        cx.notify();
                                                    }
                                                })),
                                        ),
                                )
                            }),
                        ))
                    })
                    .child(
                        TabBar::new("cond-type-tabs")
                            .segmented()
                            .xsmall()
                            .selected_index(self.cond_type)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.cond_type = *ix;
                                cx.notify();
                            }))
                            .child(Tab::new().label("Time Range"))
                            .child(Tab::new().label("Session Lock"))
                            .child(Tab::new().label("Process")),
                    )
                    .when(self.cond_type == 0, |this| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().w(px(86.)).child(Input::new(&self.cond_start_input).small()))
                                .child(div().text_xs().text_color(theme.muted_foreground).child("to"))
                                .child(div().w(px(86.)).child(Input::new(&self.cond_end_input).small()))
                                .child(
                                    Button::new("add-cond-time")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("Add")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_condition(cx);
                                        })),
                                ),
                        )
                    })
                    .when(self.cond_type == 1, |this| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    TabBar::new("cond-lock-state")
                                        .segmented()
                                        .xsmall()
                                        .selected_index(usize::from(self.cond_locked))
                                        .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                            this.cond_locked = *ix == 1;
                                            cx.notify();
                                        }))
                                        .child(Tab::new().label("Unlocked"))
                                        .child(Tab::new().label("Locked")),
                                )
                                .child(
                                    Button::new("add-cond-lock")
                                        .outline()
                                        .small()
                                        .icon(IconName::Plus)
                                        .label("Add")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.add_condition(cx);
                                        })),
                                ),
                        )
                    })
                    .when(self.cond_type == 2, |this| {
                        this.child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .flex_1()
                                                .child(Input::new(&self.cond_proc_input).small()),
                                        )
                                        .child(
                                            Button::new("add-cond-proc")
                                                .outline()
                                                .small()
                                                .icon(IconName::Plus)
                                                .label("Add")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.add_condition(cx);
                                                })),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            TabBar::new("cond-proc-state")
                                                .segmented()
                                                .xsmall()
                                                .selected_index(usize::from(self.cond_proc_running))
                                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                    this.cond_proc_running = *ix == 1;
                                                    cx.notify();
                                                }))
                                                .child(Tab::new().label("Not running"))
                                                .child(Tab::new().label("Running")),
                                        )
                                        .child(
                                            TabBar::new("cond-proc-mode")
                                                .segmented()
                                                .xsmall()
                                                .selected_index(self.cond_proc_mode.index())
                                                .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                    this.cond_proc_mode =
                                                        ProcessMatchMode::from_index(*ix);
                                                    cx.notify();
                                                }))
                                                .child(Tab::new().label("Exact"))
                                                .child(Tab::new().label("Ignore Case"))
                                                .child(Tab::new().label("Contains")),
                                        ),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_4()
                    .flex_wrap()
                    .items_center()
                    .child(
                        Checkbox::new("opt-run-on-startup")
                            .checked(self.run_on_startup)
                            .label("Apply on startup if active")
                            .on_change(cx.listener(|this, next: &bool, _, cx| {
                                this.run_on_startup = *next;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("opt-stop-on-match")
                            .checked(self.stop_on_match)
                            .label("Stop matching later rules")
                            .on_change(cx.listener(|this, next: &bool, _, cx| {
                                this.stop_on_match = *next;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Delay (s):"),
                            )
                            .child(div().w(px(76.)).child(Input::new(&self.delay_input).small())),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Cooldown (s):"),
                            )
                            .child(div().w(px(76.)).child(Input::new(&self.cooldown_input).small())),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Rule group (optional):"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .max_w(px(220.))
                            .child(Input::new(&self.group_input).small()),
                    ),
            ),
            )
    }
}
