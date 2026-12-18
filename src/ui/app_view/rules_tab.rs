use super::*;

impl AppView {
    pub(super) fn render_rules_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let all_rules = store_snap.all_rules();
        let known_devices = store_snap.devices.clone();
        let total_count = all_rules.len();

        let query = self.search_query.trim().to_lowercase();
        let can_reorder = query.is_empty() && self.filter == RuleFilter::All;

        let filtered: Vec<(usize, Rule)> = all_rules
            .into_iter()
            .enumerate()
            .filter(|(_, r)| match self.filter {
                RuleFilter::All => true,
                RuleFilter::Active => r.enabled,
                RuleFilter::Paused => !r.enabled,
            })
            .filter(|(_, r)| {
                if query.is_empty() {
                    return true;
                }
                let trig_str: String = r
                    .triggers
                    .iter()
                    .map(Trigger::label)
                    .collect::<Vec<_>>()
                    .join(" ");
                let target_str = r
                    .action
                    .target_summary_override(&known_devices)
                    .unwrap_or_else(|| r.device_target.summary(&known_devices));
                let hay = format!(
                    "{} {} {} {}",
                    r.name,
                    trig_str,
                    r.action.summary(),
                    target_str
                )
                .to_lowercase();
                hay.contains(&query)
            })
            .collect();

        let rule_cards: Vec<AnyElement> = filtered
            .into_iter()
            .map(|(orig_idx, rule)| {
                self.render_rule_card(
                    rule,
                    orig_idx,
                    total_count,
                    can_reorder,
                    &known_devices,
                    cx,
                )
                .into_any_element()
            })
            .collect();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Automation Rules"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Evaluated top to bottom — matching enabled rules run in order unless stopped."),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("import-rules-btn")
                                    .outline()
                                    .small()
                                    .icon(IconName::Download)
                                    .label("Import")
                                    .tooltip("Import rules JSON from clipboard (merges)")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let Some(item) = cx.read_from_clipboard() else {
                                            push_toast(window, "Clipboard is empty", true, cx);
                                            return;
                                        };
                                        let Some(text) = item.text() else {
                                            push_toast(
                                                window,
                                                "Clipboard does not contain text",
                                                true,
                                                cx,
                                            );
                                            return;
                                        };
                                        let handle = this.store.read(cx).rules.clone();
                                        match app_state::import_rules_json(&handle, &text, false) {
                                            Ok(n) => {
                                                this.store.update(cx, |_, cx| cx.notify());
                                                push_toast(
                                                    window,
                                                    format!("Imported {n} rule(s) from clipboard"),
                                                    false,
                                                    cx,
                                                );
                                            }
                                            Err(e) => push_toast(window, e, true, cx),
                                        }
                                    })),
                            )
                            .when(total_count > 0, |this| {
                                this.child(
                                    Button::new("export-rules-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Upload)
                                        .label("Export")
                                        .tooltip("Copy rules JSON to clipboard")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            let count = app_state::get_rules(&handle).len();
                                            match app_state::export_rules_json(&handle) {
                                                Ok(json) => {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(json),
                                                    );
                                                    push_toast(
                                                        window,
                                                        format!(
                                                            "Copied {count} rule(s) JSON to clipboard"
                                                        ),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                            })
                            .when(total_count > 0, |this| {
                                this.child(
                                    Button::new("enable-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Play)
                                        .label("Enable All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, true) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules enabled", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("pause-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Pause)
                                        .label("Pause All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, false) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules paused", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search_input)
                                .small()
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                ),
                        ),
                    )
                    .child(
                        TabBar::new("rule-filter-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.filter.index())
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.filter = RuleFilter::from_index(*ix);
                                cx.notify();
                            }))
                            .child(Tab::new().label("All"))
                            .child(Tab::new().label("Active"))
                            .child(Tab::new().label("Paused")),
                    ),
            )
            .child(if total_count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new()
                            .border_1()
                            .header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .with_variant(EmptyMediaVariant::Icon)
                                            .child(Icon::new(IconName::Zap).large()),
                                    )
                                    .title(EmptyTitle::new().child("No RGB automation rules yet"))
                                    .description(EmptyDescription::new().child(
                                        "Create your first trigger → action rule to automatically turn off LEDs on screen lock, switch colors when a game launches, or follow a daily schedule.",
                                    )),
                            )
                            .child(
                                Button::new("empty-create-rule")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("Create First Rule")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        RuleEditorView::open_in_sheet(
                                            this.store.clone(),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            } else if rule_cards.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Search).large()),
                                )
                                .title(EmptyTitle::new().child("No matching rules"))
                                .description(EmptyDescription::new().child(
                                    "Try clearing your search query or switching the filter to All.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("rules-scroll-area")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2p5()
                    .children(rule_cards)
                    .into_any_element()
            })
    }

    pub(super) fn render_rule_card(
        &self,
        rule: Rule,
        orig_idx: usize,
        total_count: usize,
        can_reorder: bool,
        known_devices: &[RgbDevice],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_border = theme.primary.opacity(0.55);
        let rule_id = rule.id.clone();
        let rule_name = rule.name.clone();
        let enabled = rule.enabled;
        let can_up = can_reorder && orig_idx > 0;
        let can_down = can_reorder && orig_idx + 1 < total_count;

        let trigger_labels: Vec<String> = rule.triggers.iter().map(Trigger::label).collect();
        let primary_trigger = trigger_labels
            .first()
            .cloned()
            .unwrap_or_else(|| "No triggers".to_string());
        let extra_triggers = trigger_labels.len().saturating_sub(1);
        let all_triggers_str = trigger_labels.join(" · ");

        let action_summary = rule.action.summary();
        let device_summary = rule
            .action
            .target_summary_override(known_devices)
            .unwrap_or_else(|| rule.device_target.summary(known_devices));

        let wp_palette = self.store.read(cx).wallpaper_palette.clone();
        let accent_color = if !enabled {
            theme.border
        } else {
            match &rule.action {
                RgbAction::SetColor { hex, .. } => hex_to_hsla(hex),
                RgbAction::SetZoneColors { assignments } => assignments
                    .iter()
                    .find(|a| !a.turn_off)
                    .map(|a| hex_to_hsla(&a.hex))
                    .unwrap_or(theme.primary),
                RgbAction::MatchWallpaper { mode, .. } => wp_palette
                    .as_ref()
                    .map(|p| hex_to_hsla(p.color_for_mode(*mode)))
                    .unwrap_or(theme.primary),
                RgbAction::LoadProfile { .. }
                | RgbAction::RestorePrevious
                | RgbAction::SetMode { .. } => theme.primary,
                RgbAction::Flash { hex, .. } => hex_to_hsla(hex),
                RgbAction::TurnOff => theme.muted_foreground,
            }
        };

        let id_up = rule_id.clone();
        let id_down = rule_id.clone();
        let id_toggle = rule_id.clone();
        let id_run = rule_id.clone();
        let id_edit = rule_id.clone();
        let id_dup = rule_id.clone();
        let id_del = rule_id.clone();
        let name_del = rule_name.clone();

        h_flex()
            .id(("rule-card", orig_idx))
            .w_full()
            .items_center()
            .gap_3()
            .pl_0()
            .pr_3()
            .py_3()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.28))
            .border_1()
            .border_color(theme.border)
            .hover(move |s| s.border_color(hover_border))
            .overflow_hidden()
            .child(
                div()
                    .w(px(4.))
                    .h_full()
                    .min_h(px(46.))
                    .rounded_r_sm()
                    .bg(accent_color),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        Button::new(("move-up", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronUp)
                            .disabled(!can_up)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_up, -1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    )
                    .child(
                        Button::new(("move-down", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown)
                            .disabled(!can_down)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_down, 1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    ),
            )
            .child(
                Switch::new(("rule-switch", orig_idx))
                    .small()
                    .checked(enabled)
                    .on_change(cx.listener(move |this, _, window, cx| {
                        let handle = this.store.read(cx).rules.clone();
                        match app_state::toggle_rule(&handle, &id_toggle) {
                            Ok(_) => this.store.update(cx, |_, cx| cx.notify()),
                            Err(e) => push_toast(window, e, true, cx),
                        }
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .truncate()
                                    .text_color(if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(rule_name),
                            )
                            .child(if enabled {
                                Tag::success().outline().xsmall().child("Active")
                            } else {
                                Tag::secondary().xsmall().child("Paused")
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Tag::info().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Zap).xsmall())
                                        .child(if extra_triggers > 0 {
                                            format!("{primary_trigger} +{extra_triggers}")
                                        } else {
                                            primary_trigger
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("→"),
                            )
                            .child(match &rule.action {
                                RgbAction::SetColor { hex, percent, .. } => {
                                    let dot = hex_scaled_to_hsla(hex, *percent);
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(10.))
                                                    .rounded_full()
                                                    .bg(dot)
                                                    .border_1()
                                                    .border_color(theme.border),
                                            )
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::SetZoneColors { assignments } => {
                                    let dots: Vec<Hsla> = assignments
                                        .iter()
                                        .take(4)
                                        .map(|a| {
                                            if a.turn_off {
                                                theme.muted_foreground.opacity(0.45)
                                            } else {
                                                hex_scaled_to_hsla(&a.hex, a.percent)
                                            }
                                        })
                                        .collect();
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                h_flex().gap_0p5().items_center().children(
                                                    dots.into_iter().map(|dot| {
                                                        div()
                                                            .size(px(9.))
                                                            .rounded_full()
                                                            .bg(dot)
                                                            .border_1()
                                                            .border_color(theme.border)
                                                    }),
                                                ),
                                            )
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::MatchWallpaper { mode, .. } => {
                                    let dots: Vec<Hsla> = match &wp_palette {
                                        Some(p) => match mode {
                                            WallpaperColorMode::Palette
                                            | WallpaperColorMode::Flow => {
                                                p.colors.iter().take(4).map(|h| hex_to_hsla(h)).collect()
                                            }
                                            _ => vec![hex_to_hsla(p.color_for_mode(*mode))],
                                        },
                                        None => Vec::new(),
                                    };
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .when(dots.is_empty(), |this| {
                                                this.child(Icon::new(IconName::Sparkles).xsmall())
                                            })
                                            .when(!dots.is_empty(), |this| {
                                                this.child(
                                                    h_flex().gap_0p5().items_center().children(
                                                        dots.into_iter().map(|dot| {
                                                            div()
                                                                .size(px(9.))
                                                                .rounded_full()
                                                                .bg(dot)
                                                                .border_1()
                                                                .border_color(theme.border)
                                                        }),
                                                    ),
                                                )
                                            })
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::LoadProfile { .. } => {
                                    Tag::primary().outline().small().child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(Icon::new(IconName::Layers).xsmall())
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::RestorePrevious => {
                                    Tag::primary().outline().small().child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(Icon::new(IconName::RefreshCw).xsmall())
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::SetMode { .. } => Tag::primary().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Sparkles).xsmall())
                                        .child(action_summary),
                                ),
                                RgbAction::Flash { .. } => Tag::primary().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Zap).xsmall())
                                        .child(action_summary),
                                ),
                                RgbAction::TurnOff => Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Power).xsmall())
                                        .child(action_summary),
                                ),
                            })
                            .child(
                                Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Cpu).xsmall())
                                        .child(device_summary),
                                ),
                            ),
                    )
                    .when(extra_triggers > 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(all_triggers_str),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new(("run-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Play)
                            .label("Run")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_run) {
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        r.name,
                                        "Manual Run".to_string(),
                                        r.action,
                                        r.device_target,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("edit-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Pencil)
                            .label("Edit")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_edit) {
                                    RuleEditorView::open_in_sheet(
                                        this.store.clone(),
                                        Some(r),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("dup-rule", orig_idx))
                            .ghost()
                            .small()
                            .icon(IconName::Copy)
                            .tooltip("Duplicate rule")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::duplicate_rule(&handle, &id_dup) {
                                    Ok(Some(copy)) => {
                                        this.store.update(cx, |_, cx| cx.notify());
                                        push_toast(
                                            window,
                                            format!("Duplicated as \"{}\"", copy.name),
                                            false,
                                            cx,
                                        );
                                    }
                                    Ok(None) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    )
                    .child(
                        Button::new(("delete-rule", orig_idx))
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Trash).text_color(theme.danger))
                            .tooltip("Delete rule")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let store = this.store.clone();
                                let del_id = id_del.clone();
                                let del_name = name_del.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let store_ok = store.clone();
                                    let id_ok = del_id.clone();
                                    let name_ok = del_name.clone();
                                    alert
                                        .title("Delete Rule?")
                                        .description(format!(
                                            "Are you sure you want to permanently delete \"{del_name}\"?"
                                        ))
                                        .show_cancel(true)
                                        .ok_text("Delete")
                                        .ok_variant(ButtonVariant::Danger)
                                        .on_ok(move |_, window, cx| {
                                            let handle = store_ok.read(cx).rules.clone();
                                            match app_state::delete_rule(&handle, &id_ok) {
                                                Ok(()) => {
                                                    store_ok.update(cx, |_, cx| cx.notify());
                                                    push_toast(
                                                        window,
                                                        format!("Deleted rule \"{name_ok}\""),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                            true
                                        })
                                });
                            })),
                    ),
            )
    }

}
