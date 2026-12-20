use super::*;

impl RuleEditorView {
    pub(super) fn render_options_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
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
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    }))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(if self.advanced_open {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .size(px(14.))
                                .text_color(p.text_muted),
                            )
                            .child(micro_label("Conditions & Options", p.text_dim))
                            .when(active_count > 0, |this| {
                                this.child(
                                    div()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(5.))
                                        .bg(p.accent_soft)
                                        .text_size(px(10.))
                                        .font_medium()
                                        .text_color(p.accent)
                                        .child(format!("{active_count} active")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_dim)
                            .child(if self.advanced_open {
                                "Hide"
                            } else {
                                "Guards, delay, cooldown, startup"
                            }),
                    ),
            )
            .content(
                v_flex()
                    .pt_3p5()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .p_3p5()
                            .rounded(px(10.))
                            .bg(p.surface_subtle)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(p.text)
                                            .child("Guard conditions (all must match)"),
                                    )
                                    .child(
                                        segmented_tabs(
                                            "cond-type-tabs",
                                            ["Time Range", "Session Lock", "Process"],
                                            self.cond_type,
                                            p,
                                            {
                                                let this = cx.entity().clone();
                                                move |ix, _, cx| {
                                                    this.update(cx, |this, cx| {
                                                        this.cond_type = ix;
                                                        cx.notify();
                                                    });
                                                }
                                            },
                                        ),
                                    ),
                            )
                            .when(!self.conditions.is_empty(), |this| {
                                this.child(h_flex().flex_wrap().gap_1p5().children(
                                    self.conditions.iter().enumerate().map(|(idx, cond)| {
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .pl_2p5()
                                            .pr_1p5()
                                            .py_1()
                                            .rounded(px(8.))
                                            .bg(p.surface)
                                            .border_1()
                                            .border_color(p.border_strong)
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text)
                                                    .child(cond.label()),
                                            )
                                            .child(
                                                div()
                                                    .id(("rm-cond", idx))
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(16.))
                                                    .rounded(px(4.))
                                                    .text_color(p.text_muted)
                                                    .hover(move |s| {
                                                        s.text_color(p.text).bg(p.surface_hover)
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if idx < this.conditions.len() {
                                                                this.conditions.remove(idx);
                                                                cx.notify();
                                                            }
                                                        },
                                                    ))
                                                    .child(Icon::new(IconName::X).size(px(11.))),
                                            )
                                    }),
                                ))
                            })
                            .when(self.cond_type == 0, |this| {
                                this.child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(88.))
                                                .child(Input::new(&self.cond_start_input).small()),
                                        )
                                        .child(div().text_xs().text_color(p.text_muted).child("to"))
                                        .child(
                                            div()
                                                .w(px(88.))
                                                .child(Input::new(&self.cond_end_input).small()),
                                        )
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
                                            segmented_tabs(
                                                "cond-lock-state",
                                                ["Unlocked", "Locked"],
                                                usize::from(self.cond_locked),
                                                p,
                                                {
                                                    let this = cx.entity().clone();
                                                    move |ix, _, cx| {
                                                        this.update(cx, |this, cx| {
                                                            this.cond_locked = ix == 1;
                                                            cx.notify();
                                                        });
                                                    }
                                                },
                                            ),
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
                                        .gap_2()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .child(
                                                    div().flex_1().child(
                                                        Input::new(&self.cond_proc_input).small(),
                                                    ),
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
                                                .flex_wrap()
                                                .child(
                                                    segmented_tabs(
                                                        "cond-proc-state",
                                                        ["Not running", "Running"],
                                                        usize::from(self.cond_proc_running),
                                                        p,
                                                        {
                                                            let this = cx.entity().clone();
                                                            move |ix, _, cx| {
                                                                this.update(cx, |this, cx| {
                                                                    this.cond_proc_running =
                                                                        ix == 1;
                                                                    cx.notify();
                                                                });
                                                            }
                                                        },
                                                    ),
                                                )
                                                .child(
                                                    segmented_tabs(
                                                        "cond-proc-mode",
                                                        ["Exact", "Ignore Case", "Contains"],
                                                        self.cond_proc_mode.index(),
                                                        p,
                                                        {
                                                            let this = cx.entity().clone();
                                                            move |ix, _, cx| {
                                                                this.update(cx, |this, cx| {
                                                                    this.cond_proc_mode =
                                                                        ProcessMatchMode::from_index(
                                                                            ix,
                                                                        );
                                                                    cx.notify();
                                                                });
                                                            }
                                                        },
                                                    ),
                                                ),
                                        ),
                                )
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_6()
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
                            .gap_5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("Delay (seconds):"),
                                    )
                                    .child(
                                        div()
                                            .w(px(80.))
                                            .child(Input::new(&self.delay_input).small()),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("Cooldown (seconds):"),
                                    )
                                    .child(
                                        div()
                                            .w(px(80.))
                                            .child(Input::new(&self.cooldown_input).small()),
                                    ),
                            ),
                    ),
            )
    }
}
