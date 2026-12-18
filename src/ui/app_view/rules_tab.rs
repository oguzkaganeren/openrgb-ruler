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
                                .small()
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
                                        .small()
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
                                        .small()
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
                                    .small()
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
                                    .small()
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
                                    .small()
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

    #[allow(clippy::too_many_arguments)]
    fn render_rule_card(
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
