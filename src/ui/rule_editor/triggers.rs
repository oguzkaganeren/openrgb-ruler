use super::*;

impl RuleEditorView {
    pub(super) fn render_triggers_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let count = self.triggers.len();
        let active_types = match self.trigger_category {
            1 => TRIGGER_APP_TIME,
            2 => TRIGGER_POWER_THEME,
            _ => TRIGGER_SESSION,
        };

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(theme.muted_foreground)
                                    .child("Triggers"),
                            )
                            .when(count > 0, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground.opacity(0.8))
                                        .child(if count == 1 {
                                            "1 added".to_string()
                                        } else {
                                            format!("{count} added (any matches)")
                                        }),
                                )
                            }),
                    )
                    .child(
                        TabBar::new("trig-cat-tabs")
                            .segmented()
                            .xsmall()
                            .selected_index(self.trigger_category)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.trigger_category = *ix;
                                let first = match *ix {
                                    1 => TRIGGER_APP_TIME[0].0,
                                    2 => TRIGGER_POWER_THEME[0].0,
                                    _ => TRIGGER_SESSION[0].0,
                                };
                                this.selected_trigger_type = first;
                                cx.notify();
                            }))
                            .child(Tab::new().label("Session"))
                            .child(Tab::new().label("App & Time"))
                            .child(Tab::new().label("Power & Theme")),
                    ),
            )
            .when(!self.triggers.is_empty(), |this| {
                this.child(
                    h_flex().flex_wrap().gap_1p5().children(
                        self.triggers.iter().enumerate().map(|(idx, trig)| {
                            h_flex()
                                .items_center()
                                .gap_1()
                                .pl_2p5()
                                .pr_1()
                                .py_0p5()
                                .rounded(theme.radius_tokens().md)
                                .bg(theme.secondary.opacity(0.35))
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.foreground)
                                        .child(trig.label()),
                                )
                                .child(
                                    Button::new(("remove-trig", idx))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if idx < this.triggers.len() {
                                                this.triggers.remove(idx);
                                                cx.notify();
                                            }
                                        })),
                                )
                        }),
                    ),
                )
            })
            .child(v_flex().gap_1p5().children(active_types.chunks(3).enumerate().map(
                |(row_idx, row)| {
                    h_flex()
                        .id(("trig-grid-row", row_idx))
                        .gap_1p5()
                        .children(row.iter().map(|&(type_id, label)| {
                            let selected = self.selected_trigger_type == type_id;
                            let btn = Button::new(("trig-type", type_id))
                                .small()
                                .flex_1()
                                .label(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_trigger_type = type_id;
                                    this.error_message = None;
                                    cx.notify();
                                }));
                            if selected { btn.primary() } else { btn.outline() }
                        }))
                },
            )))
            .when(
                self.selected_trigger_type == 2
                    || self.selected_trigger_type == 3
                    || self.selected_trigger_type == 20,
                |this| {
                    this.child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&self.process_input).small()))
                                    .child(
                                        Button::new("scan-procs")
                                            .outline()
                                            .small()
                                            .icon(IconName::RefreshCw)
                                            .label("Scan")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.refresh_running_processes(cx);
                                            })),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("Match:"),
                                    )
                                    .child(
                                        TabBar::new("proc-match-mode")
                                            .segmented()
                                            .xsmall()
                                            .selected_index(self.process_match_mode.index())
                                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                                this.process_match_mode =
                                                    ProcessMatchMode::from_index(*ix);
                                                cx.notify();
                                            }))
                                            .child(Tab::new().label("Exact"))
                                            .child(Tab::new().label("Ignore Case"))
                                            .child(Tab::new().label("Contains")),
                                    ),
                            )
                            .when(!self.running_processes.is_empty(), |this| {
                                this.child(
                                    v_flex()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Running processes (click to fill):"),
                                        )
                                        .child(
                                            h_flex().flex_wrap().gap_1().children(
                                                self.running_processes.iter().enumerate().map(
                                                    |(i, proc_name)| {
                                                        let pname = proc_name.clone();
                                                        Button::new(("proc-chip", i))
                                                            .outline()
                                                            .xsmall()
                                                            .label(proc_name.clone())
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let p = pname.clone();
                                                                    this.process_input.update(
                                                                        cx,
                                                                        |input, cx| {
                                                                            input.set_value(
                                                                                p, window, cx,
                                                                            );
                                                                        },
                                                                    );
                                                                },
                                                            ))
                                                    },
                                                ),
                                            ),
                                        ),
                                )
                            }),
                    )
                },
            )
            .when(self.selected_trigger_type == 12, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Fire when battery drops to or below (%):"),
                        )
                        .child(div().w(px(76.)).child(Input::new(&self.battery_input).small())),
                )
            })
            .when(self.selected_trigger_type == 15, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Fire when max hwmon temp reaches (°C):"),
                        )
                        .child(div().w(px(76.)).child(Input::new(&self.temp_input).small())),
                )
            })
            .when(self.selected_trigger_type == 4, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Idle seconds:"),
                                )
                                .child(Button::new("idle-m10").outline().xsmall().label("-10").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(-10, window, cx)),
                                ))
                                .child(Button::new("idle-m1").outline().xsmall().label("-1").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(-1, window, cx)),
                                ))
                                .child(div().w(px(88.)).child(Input::new(&self.idle_input).small()))
                                .child(Button::new("idle-p1").outline().xsmall().label("+1").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(1, window, cx)),
                                ))
                                .child(Button::new("idle-p10").outline().xsmall().label("+10").on_click(
                                    cx.listener(|this, _, window, cx| this.adjust_idle(10, window, cx)),
                                )),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Presets:"),
                                )
                                .children(
                                    [
                                        ("30s", "30"),
                                        ("1m", "60"),
                                        ("5m", "300"),
                                        ("10m", "600"),
                                        ("30m", "1800"),
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(p_idx, (lbl, secs))| {
                                        Button::new(("idle-preset", p_idx))
                                            .ghost()
                                            .xsmall()
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_idle_value(secs, window, cx);
                                            }))
                                    }),
                                ),
                        ),
                )
            })
            .when(self.selected_trigger_type == 8, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("24h Time (HH:MM):"),
                                )
                                .child(div().w(px(96.)).child(Input::new(&self.time_input).small()))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Unchecked = every day"),
                                ),
                        )
                        .child(h_flex().gap_1().children(DAY_NAMES.iter().enumerate().map(
                            |(day_idx, name)| {
                                let active = self.selected_days[day_idx];
                                let btn = Button::new(("day-pill", day_idx))
                                    .xsmall()
                                    .flex_1()
                                    .label(*name)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_days[day_idx] = !this.selected_days[day_idx];
                                        cx.notify();
                                    }));
                                if active { btn.primary() } else { btn.outline() }
                            },
                        ))),
                )
            })
            .when(self.selected_trigger_type == 9, |this| {
                this.child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .px_2p5()
                        .py_2()
                        .rounded(theme.radius_tokens().md)
                        .bg(theme.background)
                        .border_1()
                        .border_color(theme.border)
                        .child(
                            Icon::new(IconName::Sparkles)
                                .xsmall()
                                .text_color(theme.primary),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Fires automatically whenever your desktop wallpaper or solid background color changes."),
                        ),
                )
            })
            .child(
                h_flex().justify_end().child(
                    Button::new("add-trigger-btn")
                        .outline()
                        .small()
                        .icon(IconName::Plus)
                        .label("Add Trigger")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.add_current_trigger(window, cx);
                        })),
                ),
            )
    }

}
