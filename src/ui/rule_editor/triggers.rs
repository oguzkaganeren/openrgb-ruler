use super::*;

impl RuleEditorView {
    pub(super) fn render_triggers_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let count = self.triggers.len();
        let active_types = match self.trigger_category {
            1 => TRIGGER_APP_TIME,
            2 => TRIGGER_POWER_THEME,
            _ => TRIGGER_SESSION,
        };
        let show_params = trigger_needs_params(self.selected_trigger_type);

        v_flex()
            .gap_3p5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(micro_label("When It Runs", p.text_dim))
                            .when(count > 0, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_muted)
                                        .child(if count == 1 {
                                            "· 1 trigger".to_string()
                                        } else {
                                            format!("· {count} triggers (any matches)")
                                        }),
                                )
                            }),
                    )
                    .child(
                        segmented_tabs(
                            "trig-cat-tabs",
                            ["Session", "App & Time", "Power & Theme"],
                            self.trigger_category,
                            p,
                            {
                                let this = cx.entity().clone();
                                move |ix, _, cx| {
                                    this.update(cx, |this, cx| {
                                        this.trigger_category = ix;
                                        let first = match ix {
                                            1 => TRIGGER_APP_TIME[0].0,
                                            2 => TRIGGER_POWER_THEME[0].0,
                                            _ => TRIGGER_SESSION[0].0,
                                        };
                                        this.selected_trigger_type = first;
                                        cx.notify();
                                    });
                                }
                            },
                        ),
                    ),
            )
            // Active triggers row
            .child(if self.triggers.is_empty() {
                div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .bg(p.surface_subtle)
                    .border_1()
                    .border_color(p.border)
                    .text_xs()
                    .text_color(p.text_dim)
                    .child("No triggers added yet. Click an event below to add it.")
                    .into_any_element()
            } else {
                h_flex()
                    .flex_wrap()
                    .gap_1p5()
                    .children(self.triggers.iter().enumerate().map(|(idx, trig)| {
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .pl_2p5()
                            .pr_1p5()
                            .py_1()
                            .rounded(px(8.))
                            .bg(p.accent_soft)
                            .border_1()
                            .border_color(p.accent.opacity(0.35))
                            .child(
                                div()
                                    .size(px(6.))
                                    .rounded_full()
                                    .bg(p.accent),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .text_color(p.text)
                                    .child(trig.label()),
                            )
                            .child(
                                div()
                                    .id(("remove-trig", idx))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(16.))
                                    .rounded(px(4.))
                                    .text_color(p.text_muted)
                                    .hover(move |s| s.text_color(p.text).bg(p.surface_hover))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if idx < this.triggers.len() {
                                            this.triggers.remove(idx);
                                            cx.notify();
                                        }
                                    }))
                                    .child(Icon::new(IconName::X).size(px(11.))),
                            )
                    }))
                    .into_any_element()
            })
            // Clean 3-column trigger tile picker
            .child(v_flex().gap_2().children(active_types.chunks(3).enumerate().map(
                |(row_idx, row)| {
                    let missing = 3usize.saturating_sub(row.len());
                    h_flex()
                        .id(("trig-grid-row", row_idx))
                        .gap_2()
                        .children(row.iter().map(|&(type_id, label)| {
                            let instant_trig = trigger_to_type_id(type_id);
                            let is_added = instant_trig
                                .as_ref()
                                .is_some_and(|t| self.triggers.contains(t));
                            let is_selected_param =
                                show_params && self.selected_trigger_type == type_id;
                            let highlighted = is_added || is_selected_param;

                            h_flex()
                                .id(("trig-type", type_id))
                                .cursor_pointer()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded(px(9.))
                                .bg(if highlighted {
                                    p.accent_soft
                                } else {
                                    p.surface_subtle
                                })
                                .border_1()
                                .border_color(if highlighted {
                                    p.accent.opacity(0.6)
                                } else {
                                    p.border
                                })
                                .hover(move |s| {
                                    if highlighted {
                                        s.border_color(p.accent)
                                    } else {
                                        s.bg(p.surface_hover).border_color(p.border_strong)
                                    }
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.error_message = None;
                                    this.selected_trigger_type = type_id;
                                    if let Some(trig) = trigger_to_type_id(type_id) {
                                        if let Some(pos) =
                                            this.triggers.iter().position(|t| t == &trig)
                                        {
                                            this.triggers.remove(pos);
                                        } else {
                                            this.triggers.push(trig);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w_0()
                                        .child(
                                            Icon::new(trigger_icon(type_id))
                                                .size(px(14.))
                                                .text_color(if highlighted {
                                                    p.accent
                                                } else {
                                                    p.text_muted
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .truncate()
                                                .text_color(if highlighted {
                                                    p.text
                                                } else {
                                                    p.text_muted
                                                })
                                                .child(label),
                                        ),
                                )
                                .child(
                                    Icon::new(if is_added {
                                        IconName::Check
                                    } else if trigger_needs_params(type_id) {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::Plus
                                    })
                                    .size(px(12.))
                                    .text_color(if is_added { p.accent } else { p.text_dim }),
                                )
                        }))
                        .children((0..missing).map(|_| div().flex_1()))
                },
            )))
            // Inline parameter panel shown only when a parameterized trigger is selected
            .when(show_params, |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3p5()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border_strong)
                        .when(
                            self.selected_trigger_type == 2
                                || self.selected_trigger_type == 3
                                || self.selected_trigger_type == 20,
                            |panel| {
                                panel
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .child(Input::new(&self.process_input).small()),
                                            )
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
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(p.text_muted)
                                                    .child("Match:"),
                                            )
                                            .child(
                                                segmented_tabs(
                                                    "proc-match-mode",
                                                    ["Exact", "Ignore Case", "Contains"],
                                                    self.process_match_mode.index(),
                                                    p,
                                                    {
                                                        let this = cx.entity().clone();
                                                        move |ix, _, cx| {
                                                            this.update(cx, |this, cx| {
                                                                this.process_match_mode =
                                                                    ProcessMatchMode::from_index(
                                                                        ix,
                                                                    );
                                                                cx.notify();
                                                            });
                                                        }
                                                    },
                                                ),
                                            ),
                                    )
                                    .when(!self.running_processes.is_empty(), |panel| {
                                        panel.child(
                                            v_flex()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(p.text_dim)
                                                        .child("Running processes (click to fill):"),
                                                )
                                                .child(h_flex().flex_wrap().gap_1().children(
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
                                                )),
                                        )
                                    })
                            },
                        )
                        .when(self.selected_trigger_type == 12, |panel| {
                            panel.child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("Fire when battery drops to or below (%):"),
                                    )
                                    .child(
                                        div().w(px(76.)).child(Input::new(&self.battery_input).small()),
                                    ),
                            )
                        })
                        .when(self.selected_trigger_type == 15, |panel| {
                            panel.child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("Fire when max hwmon temp reaches (°C):"),
                                    )
                                    .child(
                                        div().w(px(76.)).child(Input::new(&self.temp_input).small()),
                                    ),
                            )
                        })
                        .when(self.selected_trigger_type == 4, |panel| {
                            panel
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_muted)
                                                .child("Idle seconds:"),
                                        )
                                        .child(
                                            Button::new("idle-m10")
                                                .outline()
                                                .xsmall()
                                                .label("-10")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.adjust_idle(-10, window, cx)
                                                })),
                                        )
                                        .child(
                                            Button::new("idle-m1")
                                                .outline()
                                                .xsmall()
                                                .label("-1")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.adjust_idle(-1, window, cx)
                                                })),
                                        )
                                        .child(
                                            div().w(px(88.)).child(Input::new(&self.idle_input).small()),
                                        )
                                        .child(
                                            Button::new("idle-p1")
                                                .outline()
                                                .xsmall()
                                                .label("+1")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.adjust_idle(1, window, cx)
                                                })),
                                        )
                                        .child(
                                            Button::new("idle-p10")
                                                .outline()
                                                .xsmall()
                                                .label("+10")
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.adjust_idle(10, window, cx)
                                                })),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_dim)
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
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.set_idle_value(secs, window, cx);
                                                        },
                                                    ))
                                            }),
                                        ),
                                )
                        })
                        .when(self.selected_trigger_type == 8, |panel| {
                            panel
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_muted)
                                                .child("24h Time (HH:MM):"),
                                        )
                                        .child(
                                            div().w(px(96.)).child(Input::new(&self.time_input).small()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_dim)
                                                .child("Unchecked = every day"),
                                        ),
                                )
                                .child(h_flex().gap_1p5().children(DAY_NAMES.iter().enumerate().map(
                                    |(day_idx, name)| {
                                        let active = self.selected_days[day_idx];
                                        let btn = Button::new(("day-pill", day_idx))
                                            .xsmall()
                                            .flex_1()
                                            .label(*name)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_days[day_idx] =
                                                    !this.selected_days[day_idx];
                                                cx.notify();
                                            }));
                                        if active { btn.primary().outline() } else { btn.outline() }
                                    },
                                )))
                        })
                        .child(
                            h_flex().justify_end().child(
                                Button::new("add-trigger-btn")
                                    .primary()
                                    .outline()
                                    .h(px(34.))
                                    .px_4()
                                    .icon(IconName::Plus)
                                    .label("Add Trigger")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_current_trigger(window, cx);
                                    })),
                            ),
                        ),
                )
            })
    }
}
