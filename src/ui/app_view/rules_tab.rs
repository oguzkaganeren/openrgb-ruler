use super::*;

impl AppView {
    pub(super) fn run_simulation(&mut self, trigger: Trigger, cx: &mut Context<Self>) {
        let rules = self.store.read(cx).all_rules();
        let label = trigger.label();
        self.sim_last_trigger = Some(label);
        cx.notify();

        cx.spawn(async move |this, cx| {
            let results = cx
                .background_executor()
                .spawn(async move { crate::watcher::simulate_trigger_now(&rules, &trigger) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.sim_results = results;
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_rules_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let snap = self.store.read(cx);
        let all_rules = snap.all_rules();
        let known_devices = snap.devices.clone();
        let total_count = all_rules.len();
        let active_count = all_rules.iter().filter(|r| r.enabled).count();
        let dev_count = known_devices.len();
        let total_leds: u32 = known_devices.iter().map(|d| d.total_leds()).sum();
        let openrgb_ok = snap.openrgb_available;
        let wp_palette = snap.wallpaper_palette.clone();
        let wp_mode = self.quick_wallpaper_mode;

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
                format!(
                    "{} {} {} {}",
                    r.name,
                    trig_str,
                    r.action.summary(),
                    target_str
                )
                .to_lowercase()
                .contains(&query)
            })
            .collect();

        let filtered_len = filtered.len();
        let cards_content: AnyElement = if total_count == 0 {
            div()
                .flex_1()
                .flex()
                .pt_4()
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
                                .title(EmptyTitle::new().child("No rules yet"))
                                .description(EmptyDescription::new().child(
                                    "Create a trigger → action rule to automate LEDs on lock, app launch, idle, or schedule.",
                                )),
                        )
                        .child(
                            Button::new("empty-create-rule")
                                .primary()
                                .outline()
                                .h(px(34.))
                                .px_4()
                                .icon(IconName::Plus)
                                .label("New Rule")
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
        } else if filtered.is_empty() {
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
                                    .child(Icon::new(IconName::Search).large()),
                            )
                            .title(EmptyTitle::new().child("No matching rules"))
                            .description(EmptyDescription::new().child(
                                "Try clearing your search query or switching the filter to All.",
                            )),
                    ),
                )
                .into_any_element()
        } else if self.rules_grid {
            v_flex()
                .gap_3()
                .children(filtered.chunks(2).enumerate().map(|(row_i, pair)| {
                    let cols: Vec<AnyElement> = pair
                        .iter()
                        .map(|(orig_idx, rule)| {
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(self.render_rule_card(
                                    rule,
                                    *orig_idx,
                                    total_count,
                                    can_reorder,
                                    &known_devices,
                                    true,
                                    cx,
                                ))
                                .into_any_element()
                        })
                        .collect();
                    let odd = pair.len() == 1;
                    h_flex()
                        .id(("rules-grid-row", row_i))
                        .gap_3()
                        .items_stretch()
                        .children(cols)
                        .when(odd, |this| this.child(div().flex_1()))
                }))
                .into_any_element()
        } else {
            v_flex()
                .gap_2p5()
                .children(filtered.iter().map(|(orig_idx, rule)| {
                    self.render_rule_card(
                        rule,
                        *orig_idx,
                        total_count,
                        can_reorder,
                        &known_devices,
                        false,
                        cx,
                    )
                }))
                .into_any_element()
        };

        let store_for_menu = self.store.clone();
        let store_for_templates = self.store.clone();
        let store_for_groups = self.store.clone();
        let view_for_sim = cx.entity().clone();
        let rule_groups = app_state::list_groups(&self.store.read(cx).rules);
        let mut sim_triggers = vec![
            Trigger::SystemLock,
            Trigger::SystemUnlock,
            Trigger::SessionActive,
            Trigger::Suspend,
            Trigger::Resume,
            Trigger::WallpaperChanged,
            Trigger::PowerAc,
            Trigger::PowerBattery,
            Trigger::ThemeDark,
            Trigger::ThemeLight,
            Trigger::MediaPlaying,
            Trigger::MediaPaused,
            Trigger::CameraActive,
            Trigger::CameraInactive,
            Trigger::TemperatureAbove { threshold_c: 80 },
        ];
        for r in self.store.read(cx).all_rules() {
            for t in r.triggers {
                if matches!(
                    t,
                    Trigger::TemperatureAbove { .. } | Trigger::ActiveWindowMatch { .. }
                ) && !sim_triggers.contains(&t)
                {
                    sim_triggers.push(t);
                }
            }
        }
        let has_rules = total_count > 0;
        let kpi_surface = if p.is_dark {
            p.surface.opacity(0.86)
        } else {
            p.surface
        };

        let filter_tab = |id: &'static str, label: &'static str, target: RuleFilter| {
            let active = self.filter == target;
            v_flex()
                .id(id)
                .cursor_pointer()
                .gap_2()
                .px_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.filter = target;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_medium()
                        .text_color(if active { p.text } else { p.text_muted })
                        .child(label),
                )
                .child(div().h(px(2.)).w_full().rounded_full().bg(if active {
                    p.accent
                } else {
                    gpui_kit::transparent_black()
                }))
        };

        v_flex()
            .id("rules-scroll-area")
            .size_full()
            .overflow_y_scrollbar()
            .px_7()
            .py_6()
            .gap_5()
            .child(
                // Display header (Irori / Kopuz style)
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
                                    .child("Rules"),
                            )
                            .child(div().text_xs().text_color(p.text_muted).child(
                                if total_count == 0 {
                                    "Automate RGB lighting from system events".to_string()
                                } else {
                                    format!(
                                        "{total_count} rule{} · evaluated top to bottom",
                                        if total_count == 1 { "" } else { "s" }
                                    )
                                },
                            )),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(!rule_groups.is_empty(), |this| {
                                this.child(
                                    Button::new("rules-groups-btn")
                                        .outline()
                                        .h(px(34.))
                                        .px_3p5()
                                        .icon(IconName::Folder)
                                        .label("Groups")
                                        .dropdown_menu_with_anchor(
                                            Anchor::TopRight,
                                            move |mut menu, _, _| {
                                                for g in &rule_groups {
                                                    let s_grp = store_for_groups.clone();
                                                    let g_name = g.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(format!(
                                                            "Activate: {g_name}"
                                                        ))
                                                        .icon(IconName::Play)
                                                        .on_click(move |_, window, cx| {
                                                            let handle =
                                                                s_grp.read(cx).rules.clone();
                                                            match app_state::activate_group(
                                                                &handle, &g_name,
                                                            ) {
                                                                Ok(n) => {
                                                                    s_grp.update(cx, |_, cx| {
                                                                        cx.notify()
                                                                    });
                                                                    push_toast(
                                                                        window,
                                                                        format!(
                                                                            "Activated group \"{g_name}\" ({n} rule(s))"
                                                                        ),
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    push_toast(window, e, true, cx)
                                                                }
                                                            }
                                                        }),
                                                    );
                                                }
                                                menu
                                            },
                                        ),
                                )
                            })
                            .when(has_rules, |this| {
                                this.child(
                                    Button::new("rules-sim-btn")
                                        .outline()
                                        .h(px(34.))
                                        .px_3p5()
                                        .icon(IconName::Activity)
                                        .label("Simulate")
                                        .dropdown_menu_with_anchor(
                                            Anchor::TopRight,
                                            move |mut menu, _, _| {
                                                for trig in &sim_triggers {
                                                    let v = view_for_sim.clone();
                                                    let t = trig.clone();
                                                    menu = menu.item(
                                                        PopupMenuItem::new(trig.label())
                                                            .icon(IconName::Play)
                                                            .on_click(move |_, _, cx| {
                                                                v.update(cx, |this, cx| {
                                                                    this.run_simulation(
                                                                        t.clone(),
                                                                        cx,
                                                                    );
                                                                });
                                                            }),
                                                    );
                                                }
                                                menu
                                            },
                                        ),
                                )
                            })
                            .child(
                                Button::new("rules-templates-btn")
                                    .outline()
                                    .h(px(34.))
                                    .px_3p5()
                                    .icon(IconName::LayoutDashboard)
                                    .label("Templates")
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        move |mut menu, _, _| {
                                            for tpl in crate::templates::RULE_TEMPLATES {
                                                let s_add = store_for_templates.clone();
                                                let tpl_id = tpl.id;
                                                let tpl_name = tpl.name;
                                                menu = menu.item(
                                                    PopupMenuItem::new(tpl_name)
                                                        .icon(IconName::Plus)
                                                        .on_click(move |_, window, cx| {
                                                            let Some(rule) =
                                                                crate::templates::build_template_rule(
                                                                    tpl_id,
                                                                )
                                                            else {
                                                                return;
                                                            };
                                                            let handle =
                                                                s_add.read(cx).rules.clone();
                                                            match app_state::add_rule(&handle, rule)
                                                            {
                                                                Ok(()) => {
                                                                    s_add.update(cx, |_, cx| {
                                                                        cx.notify()
                                                                    });
                                                                    push_toast(
                                                                        window,
                                                                        format!(
                                                                            "Added template: {tpl_name}"
                                                                        ),
                                                                        false,
                                                                        cx,
                                                                    );
                                                                }
                                                                Err(e) => {
                                                                    push_toast(window, e, true, cx)
                                                                }
                                                            }
                                                        }),
                                                );
                                            }
                                            menu
                                        },
                                    ),
                            )
                            .child(
                                Button::new("rules-more-btn")
                                    .outline()
                                    .h(px(34.))
                                    .w(px(34.))
                                    .icon(IconName::Ellipsis)
                                    .tooltip("More actions")
                                    .dropdown_menu_with_anchor(
                                        Anchor::TopRight,
                                        move |menu, _, _| {
                                            let s_undo = store_for_menu.clone();
                                            let s_redo = store_for_menu.clone();
                                            let s_enable = store_for_menu.clone();
                                            let s_pause = store_for_menu.clone();
                                            let s_import = store_for_menu.clone();
                                            let s_export = store_for_menu.clone();
                                            menu.item(
                                                PopupMenuItem::new("Undo")
                                                    .icon(IconName::Undo2)
                                                    .disabled(!app_state::can_undo())
                                                    .on_click(move |_, window, cx| {
                                                        let handle = s_undo.read(cx).rules.clone();
                                                        match app_state::undo_rules(&handle) {
                                                            Ok(true) => {
                                                                s_undo
                                                                    .update(cx, |_, cx| cx.notify());
                                                                push_toast(
                                                                    window,
                                                                    "Undid last rule change",
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Ok(false) => {}
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new("Redo")
                                                    .icon(IconName::Redo2)
                                                    .disabled(!app_state::can_redo())
                                                    .on_click(move |_, window, cx| {
                                                        let handle = s_redo.read(cx).rules.clone();
                                                        match app_state::redo_rules(&handle) {
                                                            Ok(true) => {
                                                                s_redo
                                                                    .update(cx, |_, cx| cx.notify());
                                                                push_toast(
                                                                    window,
                                                                    "Redid rule change",
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Ok(false) => {}
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .separator()
                                            .item(
                                                PopupMenuItem::new("Enable All")
                                                    .icon(IconName::Play)
                                                    .disabled(!has_rules)
                                                    .on_click(move |_, window, cx| {
                                                        let handle = s_enable.read(cx).rules.clone();
                                                        match app_state::set_all_enabled(
                                                            &handle, true,
                                                        ) {
                                                            Ok(()) => {
                                                                s_enable
                                                                    .update(cx, |_, cx| cx.notify());
                                                                push_toast(
                                                                    window,
                                                                    "All rules enabled",
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new("Pause All")
                                                    .icon(IconName::Pause)
                                                    .disabled(!has_rules)
                                                    .on_click(move |_, window, cx| {
                                                        let handle = s_pause.read(cx).rules.clone();
                                                        match app_state::set_all_enabled(
                                                            &handle, false,
                                                        ) {
                                                            Ok(()) => {
                                                                s_pause
                                                                    .update(cx, |_, cx| cx.notify());
                                                                push_toast(
                                                                    window,
                                                                    "All rules paused",
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .separator()
                                            .item(
                                                PopupMenuItem::new("Import from Clipboard")
                                                    .icon(IconName::Download)
                                                    .on_click(move |_, window, cx| {
                                                        let Some(item) = cx.read_from_clipboard()
                                                        else {
                                                            push_toast(
                                                                window,
                                                                "Clipboard is empty",
                                                                true,
                                                                cx,
                                                            );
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
                                                        let handle = s_import.read(cx).rules.clone();
                                                        match app_state::import_rules_json(
                                                            &handle, &text, false,
                                                        ) {
                                                            Ok(n) => {
                                                                s_import
                                                                    .update(cx, |_, cx| cx.notify());
                                                                push_toast(
                                                                    window,
                                                                    format!(
                                                                        "Imported {n} rule(s) from clipboard"
                                                                    ),
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                            .item(
                                                PopupMenuItem::new("Export to Clipboard")
                                                    .icon(IconName::Upload)
                                                    .disabled(!has_rules)
                                                    .on_click(move |_, window, cx| {
                                                        let handle = s_export.read(cx).rules.clone();
                                                        let count =
                                                            app_state::get_rules(&handle).len();
                                                        match app_state::export_rules_json(&handle) {
                                                            Ok(json) => {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(json),
                                                                );
                                                                push_toast(
                                                                    window,
                                                                    format!(
                                                                        "Copied {count} rule(s) to clipboard"
                                                                    ),
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                push_toast(window, e, true, cx)
                                                            }
                                                        }
                                                    }),
                                            )
                                        },
                                    ),
                            )
                            .child(
                                Button::new("new-rule-btn")
                                    .primary()
                                    .outline()
                                    .h(px(34.))
                                    .px_4()
                                    .icon(IconName::Plus)
                                    .label("New Rule")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        RuleEditorView::open_in_sheet(
                                            this.store.clone(),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(
                // 3 compact KPI stat cards (Irori Stats / Kopuz Library style)
                h_flex()
                    .gap_3()
                    .items_stretch()
                    .child(
                        v_flex()
                            .flex_1()
                            .justify_between()
                            .gap_1p5()
                            .px_4()
                            .py_3p5()
                            .rounded(px(12.))
                            .bg(kpi_surface)
                            .border_1()
                            .border_color(p.border)
                            .child(micro_label("Active Rules", p.text_dim))
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(22.))
                                            .font_bold()
                                            .text_color(p.text)
                                            .child(active_count.to_string()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child(format!("of {total_count}")),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .id("kpi-devices")
                            .cursor_pointer()
                            .flex_1()
                            .gap_1p5()
                            .px_4()
                            .py_3p5()
                            .rounded(px(12.))
                            .bg(kpi_surface)
                            .border_1()
                            .border_color(p.border)
                            .hover(move |s| s.border_color(p.border_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_tab = ActiveTab::Devices;
                                cx.notify();
                            }))
                            .child(micro_label("Hardware", p.text_dim))
                            .child(
                                h_flex()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(22.))
                                            .font_bold()
                                            .text_color(p.text)
                                            .child(dev_count.to_string()),
                                    )
                                    .child(div().text_xs().text_color(if openrgb_ok {
                                        p.text_muted
                                    } else {
                                        p.danger
                                    }).child(if !openrgb_ok {
                                        "offline".to_string()
                                    } else if total_leds > 0 {
                                        format!("{total_leds} LEDs")
                                    } else {
                                        "connected".to_string()
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .id("kpi-wallpaper")
                            .flex_1()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .px_4()
                            .py_3p5()
                            .rounded(px(12.))
                            .bg(kpi_surface)
                            .border_1()
                            .border_color(p.border)
                            .child(
                                v_flex()
                                    .gap_2()
                                    .min_w_0()
                                    .child(micro_label(
                                        format!("Wallpaper · {}", wp_mode.label()),
                                        p.text_dim,
                                    ))
                                    .child(match &wp_palette {
                                        Some(wp) => h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .children(wp.colors.iter().take(5).map(|hex| {
                                                div()
                                                    .size(px(18.))
                                                    .rounded_full()
                                                    .bg(hex_to_hsla(hex))
                                                    .border_1()
                                                    .border_color(p.border_strong)
                                            }))
                                            .into_any_element(),
                                        None => div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("Detecting...")
                                            .into_any_element(),
                                    }),
                            )
                            .child(
                                Button::new("kpi-wp-sync")
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Sparkles)
                                    .label("Sync")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.sync_wallpaper_now("Quick Sync", window, cx);
                                    })),
                            ),
                    ),
            )
            .when(total_count > 0, |this| {
                this.child(
                    // Underline filter tabs + list/grid switcher (Irori style)
                    h_flex()
                        .justify_between()
                        .items_end()
                        .border_b_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_4()
                                .items_end()
                                .child(filter_tab("rf-all", "All", RuleFilter::All))
                                .child(filter_tab("rf-active", "Active", RuleFilter::Active))
                                .child(filter_tab("rf-paused", "Paused", RuleFilter::Paused))
                                .when(!query.is_empty(), |this| {
                                    this.child(
                                        div()
                                            .pb_2()
                                            .text_xs()
                                            .text_color(p.text_dim)
                                            .child(format!("{filtered_len} shown")),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .gap_0p5()
                                .pb_1p5()
                                .items_center()
                                .child(
                                    Button::new("rules-view-list")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::List).text_color(
                                            if !self.rules_grid { p.text } else { p.text_dim },
                                        ))
                                        .tooltip("List view")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.rules_grid = false;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("rules-view-grid")
                                        .ghost()
                                        .xsmall()
                                        .icon(Icon::new(IconName::LayoutGrid).text_color(
                                            if self.rules_grid { p.text } else { p.text_dim },
                                        ))
                                        .tooltip("Grid view")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.rules_grid = true;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .when_some(self.sim_last_trigger.clone(), |this, trig_label| {
                this.child(
                    v_flex()
                        .rounded(px(12.))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.border)
                        .px_4()
                        .py_3()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            Icon::new(IconName::Activity)
                                                .xsmall()
                                                .text_color(p.accent),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(p.text)
                                                .child(format!("Dry-run: {trig_label}")),
                                        ),
                                )
                                .child(
                                    Button::new("sim-dismiss-btn")
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::Close)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sim_last_trigger = None;
                                            this.sim_results.clear();
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(if self.sim_results.is_empty() {
                            div()
                                .text_xs()
                                .text_color(p.text_muted)
                                .child("No rules subscribe to this trigger.")
                                .into_any_element()
                        } else {
                            v_flex()
                                .gap_1p5()
                                .children(self.sim_results.iter().map(|res| {
                                    let (badge, color) = match &res.outcome {
                                        crate::watcher::SimulationOutcome::WouldFire => {
                                            ("Would fire".to_string(), p.success)
                                        }
                                        crate::watcher::SimulationOutcome::Disabled => {
                                            ("Disabled".to_string(), p.text_dim)
                                        }
                                        crate::watcher::SimulationOutcome::ConditionFailed(r) => {
                                            (format!("Guard failed: {r}"), p.danger)
                                        }
                                        crate::watcher::SimulationOutcome::OnCooldown(s) => {
                                            (format!("Cooldown ({s}s left)"), p.text_muted)
                                        }
                                        crate::watcher::SimulationOutcome::StoppedBy(b) => {
                                            (format!("Stopped by {b}"), p.text_muted)
                                        }
                                    };
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .min_w_0()
                                                .child(
                                                    div()
                                                        .size(px(6.))
                                                        .flex_shrink_0()
                                                        .rounded_full()
                                                        .bg(color),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .text_color(p.text)
                                                        .truncate()
                                                        .child(res.rule_name.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(p.text_dim)
                                                        .truncate()
                                                        .child(format!("→ {}", res.action_summary)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .flex_shrink_0()
                                                .text_color(color)
                                                .child(badge),
                                        )
                                }))
                                .into_any_element()
                        }),
                )
            })
            .child(cards_content)
    }
}
