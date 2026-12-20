use super::*;

impl AppView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rule_card(
        &self,
        rule: &Rule,
        orig_idx: usize,
        total_count: usize,
        can_reorder: bool,
        known_devices: &[RgbDevice],
        compact_grid: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette(cx);
        let rule_id = rule.id.clone();
        let rule_name = rule.name.clone();
        let enabled = rule.enabled;
        let can_up = can_reorder && orig_idx > 0;
        let can_down = can_reorder && orig_idx + 1 < total_count;

        let triggers_text = if rule.triggers.is_empty() {
            "No triggers".to_string()
        } else {
            rule.triggers
                .iter()
                .map(Trigger::label)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let action_summary = rule.action.summary();
        let device_summary = rule
            .action
            .target_summary_override(known_devices)
            .unwrap_or_else(|| rule.device_target.summary(known_devices));

        let mut meta_parts: Vec<String> = Vec::new();
        if !rule.conditions.is_empty() {
            meta_parts.push(format!("{} guard", rule.conditions.len()));
        }
        if rule.delay_secs > 0 {
            meta_parts.push(format!("{}s delay", rule.delay_secs));
        }
        if rule.cooldown_secs > 0 {
            meta_parts.push(format!("{}s cooldown", rule.cooldown_secs));
        }
        if rule.stop_on_match {
            meta_parts.push("stops".to_string());
        }
        let meta_text = meta_parts.join(" · ");

        // Navop-style vibrant rounded-square badge reflecting the rule's RGB action
        let wp_palette = self.store.read(cx).wallpaper_palette.clone();
        let (tile_bg, tile_icon, tile_icon_color): (Hsla, IconName, Hsla) = match &rule.action {
            RgbAction::SetColor { hex, percent, .. } => {
                let c = hex_scaled_to_hsla(hex, *percent);
                (c.opacity(0.22), IconName::Lightbulb, c)
            }
            RgbAction::SetZoneColors { assignments } => {
                let c = assignments
                    .iter()
                    .find(|a| !a.turn_off)
                    .map(|a| hex_scaled_to_hsla(&a.hex, a.percent))
                    .unwrap_or(p.accent);
                (c.opacity(0.22), IconName::Sparkles, c)
            }
            RgbAction::MatchWallpaper { mode, .. } => {
                let c = wp_palette
                    .as_ref()
                    .map(|wp| hex_to_hsla(wp.color_for_mode(*mode)))
                    .unwrap_or(p.accent);
                (c.opacity(0.22), IconName::Wallpaper, c)
            }
            RgbAction::LoadProfile { .. } => (p.accent_soft, IconName::Layers, p.accent),
            RgbAction::RestorePrevious => (p.accent_soft, IconName::RefreshCw, p.accent),
            RgbAction::SetMode { .. } => (p.accent_soft, IconName::Sparkles, p.accent),
            RgbAction::Flash { hex, .. } => {
                let c = hex_to_hsla(hex);
                (c.opacity(0.22), IconName::Zap, c)
            }
            RgbAction::Breathe { hex, .. } => {
                let c = hex_to_hsla(hex);
                (c.opacity(0.22), IconName::Activity, c)
            }
            RgbAction::GradientWave { hex_a, .. } => {
                let c = hex_to_hsla(hex_a);
                (c.opacity(0.22), IconName::Sparkles, c)
            }
            RgbAction::BatteryGradient { .. } => (p.accent_soft, IconName::Zap, p.accent),
            RgbAction::AmbientSync { .. } => (p.accent_soft, IconName::Monitor, p.accent),
            RgbAction::ThermalGradient { .. } => (p.accent_soft, IconName::Activity, p.accent),
            RgbAction::CircadianTemp { .. } => (p.accent_soft, IconName::Sun, p.accent),
            RgbAction::MatchAccentColor { .. } => (p.accent_soft, IconName::Palette, p.accent),
            RgbAction::Dim { .. } => (p.surface_subtle, IconName::Moon, p.text_muted),
            RgbAction::Sequence { .. } => (p.accent_soft, IconName::Layers, p.accent),
            RgbAction::AudioReactive { .. } => (p.accent_soft, IconName::Activity, p.accent),
            RgbAction::TurnOff => (p.surface_subtle, IconName::Power, p.text_muted),
        };

        let id_toggle = rule_id.clone();
        let id_edit = rule_id.clone();
        let id_run = rule_id.clone();
        let store_menu = self.store.clone();
        let id_menu = rule_id.clone();
        let name_menu = rule_name.clone();

        let controls = h_flex()
            .gap_1p5()
            .items_center()
            .flex_shrink_0()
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
                Button::new(("run-rule", orig_idx))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Play)
                    .tooltip("Run now")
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
                Button::new(("rule-more", orig_idx))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Ellipsis)
                    .tooltip("Actions")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                        let s_edit = store_menu.clone();
                        let id_e = id_menu.clone();
                        menu = menu.item(
                            PopupMenuItem::new("Edit")
                                .icon(IconName::Pencil)
                                .on_click(move |_, window, cx| {
                                    let handle = s_edit.read(cx).rules.clone();
                                    if let Some(r) = app_state::get_rule_by_id(&handle, &id_e) {
                                        RuleEditorView::open_in_sheet(
                                            s_edit.clone(),
                                            Some(r),
                                            window,
                                            cx,
                                        );
                                    }
                                }),
                        );
                        if can_reorder {
                            let s_up = store_menu.clone();
                            let id_up = id_menu.clone();
                            let s_down = store_menu.clone();
                            let id_down = id_menu.clone();
                            menu = menu
                                .item(
                                    PopupMenuItem::new("Move Up")
                                        .icon(IconName::ChevronUp)
                                        .disabled(!can_up)
                                        .on_click(move |_, window, cx| {
                                            let handle = s_up.read(cx).rules.clone();
                                            match app_state::move_rule(&handle, &id_up, -1) {
                                                Ok(true) => s_up.update(cx, |_, cx| cx.notify()),
                                                Ok(false) => {}
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        }),
                                )
                                .item(
                                    PopupMenuItem::new("Move Down")
                                        .icon(IconName::ChevronDown)
                                        .disabled(!can_down)
                                        .on_click(move |_, window, cx| {
                                            let handle = s_down.read(cx).rules.clone();
                                            match app_state::move_rule(&handle, &id_down, 1) {
                                                Ok(true) => s_down.update(cx, |_, cx| cx.notify()),
                                                Ok(false) => {}
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        }),
                                );
                        }
                        let s_dup = store_menu.clone();
                        let id_dup = id_menu.clone();
                        let s_del = store_menu.clone();
                        let id_del = id_menu.clone();
                        let name_del = name_menu.clone();
                        menu.item(
                            PopupMenuItem::new("Duplicate")
                                .icon(IconName::Copy)
                                .on_click(move |_, window, cx| {
                                    let handle = s_dup.read(cx).rules.clone();
                                    match app_state::duplicate_rule(&handle, &id_dup) {
                                        Ok(Some(copy)) => {
                                            s_dup.update(cx, |_, cx| cx.notify());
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
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new("Delete")
                                .icon(IconName::Trash)
                                .danger()
                                .on_click(move |_, window, cx| {
                                    let store_ok = s_del.clone();
                                    let del_id = id_del.clone();
                                    let del_name = name_del.clone();
                                    window.open_alert_dialog(cx, move |alert, _, _| {
                                        let store_ok = store_ok.clone();
                                        let id_ok = del_id.clone();
                                        let name_ok = del_name.clone();
                                        alert
                                            .title("Delete Rule?")
                                            .description(format!(
                                                "Are you sure you want to delete \"{del_name}\"?"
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
                                }),
                        )
                    }),
            );

        let icon_tile = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(38.))
            .rounded(px(10.))
            .bg(if enabled { tile_bg } else { p.surface_subtle })
            .border_1()
            .border_color(if enabled {
                tile_icon_color.opacity(0.28)
            } else {
                p.border
            })
            .child(Icon::new(tile_icon).size(px(17.)).text_color(if enabled {
                tile_icon_color
            } else {
                p.text_dim
            }));

        if compact_grid {
            v_flex()
                .id(("rule-card-g", orig_idx))
                .size_full()
                .gap_3()
                .p_4()
                .rounded(px(12.))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .hover(move |s| s.border_color(p.border_strong).bg(p.surface_hover))
                .child(
                    h_flex()
                        .justify_between()
                        .items_start()
                        .gap_2()
                        .child(icon_tile)
                        .child(controls),
                )
                .child(
                    v_flex()
                        .id(("rule-body-g", orig_idx))
                        .cursor_pointer()
                        .gap_1()
                        .min_w_0()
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
                        }))
                        .child(
                            div()
                                .text_sm()
                                .font_semibold()
                                .truncate()
                                .text_color(if enabled { p.text } else { p.text_muted })
                                .child(rule_name),
                        )
                        .child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(p.text_muted)
                                .child(triggers_text),
                        )
                        .child(
                            div()
                                .text_size(px(11.))
                                .truncate()
                                .text_color(p.text_dim)
                                .child(format!("{action_summary} · {device_summary}")),
                        ),
                )
                .into_any_element()
        } else {
            h_flex()
                .id(("rule-card", orig_idx))
                .w_full()
                .items_center()
                .gap_3p5()
                .px_4()
                .py_3p5()
                .rounded(px(12.))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .hover(move |s| s.border_color(p.border_strong).bg(p.surface_hover))
                .child(icon_tile)
                .child(
                    v_flex()
                        .id(("rule-body", orig_idx))
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .cursor_pointer()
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
                        }))
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_semibold()
                                        .truncate()
                                        .text_color(if enabled { p.text } else { p.text_muted })
                                        .child(rule_name),
                                )
                                .when_some(rule.group.clone(), |this, grp| {
                                    this.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .bg(p.accent_soft)
                                            .text_size(px(10.))
                                            .font_medium()
                                            .text_color(p.accent)
                                            .child(grp),
                                    )
                                })
                                .when(!enabled, |this| {
                                    this.child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(5.))
                                            .bg(p.surface_subtle)
                                            .text_size(px(10.))
                                            .font_medium()
                                            .text_color(p.text_dim)
                                            .child("Paused"),
                                    )
                                })
                                .when(!meta_text.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .text_xs()
                                            .truncate()
                                            .text_color(p.text_dim)
                                            .child(format!("· {meta_text}")),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_1p5()
                                .items_center()
                                .min_w_0()
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(p.text_muted)
                                        .child(triggers_text),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .flex_shrink_0()
                                        .text_color(p.text_dim)
                                        .child("→"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .flex_shrink_0()
                                        .font_medium()
                                        .text_color(if enabled {
                                            p.text.opacity(0.88)
                                        } else {
                                            p.text_muted
                                        })
                                        .child(action_summary),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .flex_shrink_0()
                                        .text_color(p.text_dim)
                                        .child("·"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .truncate()
                                        .text_color(p.text_dim)
                                        .child(device_summary),
                                ),
                        ),
                )
                .child(controls)
                .into_any_element()
        }
    }
}
