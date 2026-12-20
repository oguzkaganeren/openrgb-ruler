use super::*;

impl AppView {
    pub(super) fn render_devices_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let snap = self.store.read(cx);
        let openrgb_ok = snap.openrgb_available;
        let refreshing = snap.hardware_refreshing;
        let devices = snap.devices.clone();
        let profiles = snap.profiles.clone();
        let wp_palette = snap.wallpaper_palette.clone();
        let wp_error = snap.wallpaper_error.clone();
        let wp_refreshing = snap.wallpaper_refreshing;
        let quick_wp_mode = self.quick_wallpaper_mode;
        let flow_active = openrgb::is_color_flow_active();

        let query = self.search_query.trim().to_lowercase();
        let filtered_devices: Vec<RgbDevice> = if query.is_empty() {
            devices.clone()
        } else {
            devices
                .iter()
                .filter(|d| {
                    d.name.to_lowercase().contains(&query)
                        || d.zones
                            .iter()
                            .any(|z| z.name.to_lowercase().contains(&query))
                })
                .cloned()
                .collect()
        };
        let filtered_profiles: Vec<String> = if query.is_empty() {
            profiles.clone()
        } else {
            profiles
                .iter()
                .filter(|pr| pr.to_lowercase().contains(&query))
                .cloned()
                .collect()
        };

        let (hero_start, hero_end) = match &wp_palette {
            Some(wp) => (hex_to_hsla(&wp.dominant), hex_to_hsla(&wp.vibrant)),
            None => (p.accent, rgb(0x6366f1).into()),
        };
        let hero_alpha_a = if p.is_dark { 0.24 } else { 0.11 };
        let hero_alpha_b = if p.is_dark { 0.12 } else { 0.05 };
        let store_wp_menu = self.store.clone();

        let mode_pill = |id: &'static str, label: &'static str, mode: WallpaperColorMode| {
            let active = quick_wp_mode == mode;
            div()
                .id(id)
                .cursor_pointer()
                .px_2p5()
                .py_1()
                .rounded(px(7.))
                .text_xs()
                .font_medium()
                .bg(if active {
                    if p.is_dark {
                        hsla(0.0, 0.0, 1.0, 0.14)
                    } else {
                        p.surface
                    }
                } else {
                    gpui_kit::transparent_black()
                })
                .border_1()
                .border_color(if active {
                    p.border_strong
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if active { p.text } else { p.text_muted })
                .hover(move |s| s.text_color(p.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.quick_wallpaper_mode = mode;
                    let mut s = this.store.read(cx).settings.clone();
                    s.wallpaper_mode = mode;
                    save_settings_async(this.store.clone(), s, cx);
                    cx.notify();
                }))
                .child(label)
        };

        v_flex()
            .id("devices-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .px_7()
            .py_6()
            .gap_6()
            .child(
                // Display header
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
                                    .child("Devices"),
                            )
                            .child(div().text_xs().text_color(p.text_muted).child(format!(
                                "{} device{} · {} profile{}",
                                devices.len(),
                                if devices.len() == 1 { "" } else { "s" },
                                profiles.len(),
                                if profiles.len() == 1 { "" } else { "s" },
                            ))),
                    )
                    .child(
                        Button::new("refresh-hw-btn")
                            .outline()
                            .small()
                            .icon(IconName::RefreshCw)
                            .label(if refreshing { "Refreshing..." } else { "Refresh" })
                            .loading(refreshing)
                            .disabled(refreshing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                refresh_hardware_async(
                                    this.store.clone(),
                                    Some(window.window_handle()),
                                    true,
                                    cx,
                                );
                            })),
                    ),
            )
            .when(!openrgb_ok, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .px_4()
                        .py_3()
                        .rounded(px(12.))
                        .bg(p.danger.opacity(0.11))
                        .border_1()
                        .border_color(p.danger.opacity(0.35))
                        .child(Icon::new(IconName::CircleX).small().text_color(p.danger))
                        .child(
                            div()
                                .text_xs()
                                .text_color(p.text)
                                .child("OpenRGB not found in PATH or SDK server unreachable."),
                        ),
                )
            })
            .child(
                // Kopuz-inspired atmospheric Wallpaper Hero Card
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_4()
                    .flex_wrap()
                    .px_5()
                    .py_4()
                    .rounded(px(14.))
                    .bg(linear_gradient(
                        120.,
                        linear_color_stop(hero_start.opacity(hero_alpha_a), 0.0),
                        linear_color_stop(hero_end.opacity(hero_alpha_b), 1.0),
                    ))
                    .border_1()
                    .border_color(p.border_strong.opacity(0.75))
                    .child(
                        v_flex()
                            .gap_2p5()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(micro_label("Wallpaper Sync", p.text_muted))
                                    .when(flow_active, |this| {
                                        this.child(
                                            h_flex()
                                                .gap_1()
                                                .items_center()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_full()
                                                .bg(p.accent_soft)
                                                .text_size(px(10.))
                                                .font_semibold()
                                                .text_color(p.accent)
                                                .child(
                                                    div().size(px(5.)).rounded_full().bg(p.accent),
                                                )
                                                .child("Flowing"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_semibold()
                                    .text_color(p.text)
                                    .child(match &wp_palette {
                                        Some(wp) => wp.source_label.clone(),
                                        None => "Match LEDs to Desktop".to_string(),
                                    }),
                            )
                            .child(match (&wp_palette, &wp_error) {
                                (Some(palette), _) => {
                                    let active_single = match quick_wp_mode {
                                        WallpaperColorMode::Vibrant => {
                                            Some(palette.vibrant.clone())
                                        }
                                        WallpaperColorMode::Dominant => {
                                            Some(palette.dominant.clone())
                                        }
                                        WallpaperColorMode::Palette
                                        | WallpaperColorMode::Flow => None,
                                    };
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .children(palette.colors.iter().take(6).enumerate().map(
                                            |(idx, hex)| {
                                                let hex_click = hex.clone();
                                                let is_hi = match &active_single {
                                                    Some(t) => t.eq_ignore_ascii_case(hex),
                                                    None => true,
                                                };
                                                div()
                                                    .id(("dev-wp-swatch", idx))
                                                    .cursor_pointer()
                                                    .size(px(24.))
                                                    .rounded_full()
                                                    .bg(hex_to_hsla(hex))
                                                    .border_2()
                                                    .border_color(if is_hi {
                                                        p.text.opacity(0.9)
                                                    } else {
                                                        p.border_strong
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            execute_action_async(
                                                                this.store.clone(),
                                                                Some(window.window_handle()),
                                                                "Wallpaper Swatch".to_string(),
                                                                "Direct Control".to_string(),
                                                                RgbAction::SetColor {
                                                                    hex: hex_click.clone(),
                                                                    percent: 100,
                                                                    transition_ms: 0,
                                                                },
                                                                DeviceTarget::All,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            },
                                        ))
                                        .into_any_element()
                                }
                                (None, Some(err)) => div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(err.clone())
                                    .into_any_element(),
                                (None, None) => div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child("Detecting active desktop wallpaper...")
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        v_flex()
                            .items_end()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_0p5()
                                    .p_0p5()
                                    .rounded(px(9.))
                                    .bg(if p.is_dark {
                                        hsla(0.0, 0.0, 0.0, 0.28)
                                    } else {
                                        hsla(0.0, 0.0, 0.0, 0.05)
                                    })
                                    .child(mode_pill("wp-m-vib", "Vibrant", WallpaperColorMode::Vibrant))
                                    .child(mode_pill("wp-m-dom", "Dominant", WallpaperColorMode::Dominant))
                                    .child(mode_pill("wp-m-pal", "Palette", WallpaperColorMode::Palette))
                                    .child(mode_pill("wp-m-flw", "Flow", WallpaperColorMode::Flow)),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        Button::new("quick-wp-sync-btn")
                                            .primary()
                                            .outline()
                                            .h(px(34.))
                                            .px_4()
                                            .icon(IconName::Sparkles)
                                            .label("Sync LEDs")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.sync_wallpaper_now(
                                                    "Direct Control",
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("quick-wp-more-btn")
                                            .outline()
                                            .small()
                                            .icon(IconName::Ellipsis)
                                            .tooltip("Wallpaper options")
                                            .dropdown_menu_with_anchor(
                                                Anchor::TopRight,
                                                move |mut menu, _, _| {
                                                    if flow_active {
                                                        menu = menu
                                                            .item(
                                                                PopupMenuItem::new("Stop Flow")
                                                                    .icon(IconName::Pause)
                                                                    .on_click(|_, window, cx| {
                                                                        openrgb::stop_color_flow();
                                                                        push_toast(
                                                                            window,
                                                                            "Stopped wallpaper color flow",
                                                                            false,
                                                                            cx,
                                                                        );
                                                                        cx.refresh_windows();
                                                                    }),
                                                            )
                                                            .separator();
                                                    }
                                                    let s_ref = store_wp_menu.clone();
                                                    let s_rule = store_wp_menu.clone();
                                                    menu.item(
                                                        PopupMenuItem::new("Refresh Wallpaper")
                                                            .icon(IconName::RefreshCw)
                                                            .disabled(wp_refreshing)
                                                            .on_click(move |_, window, cx| {
                                                                refresh_wallpaper_async(
                                                                    s_ref.clone(),
                                                                    Some(window.window_handle()),
                                                                    true,
                                                                    cx,
                                                                );
                                                            }),
                                                    )
                                                    .item(
                                                        PopupMenuItem::new("Create Auto-Sync Rule")
                                                            .icon(IconName::Plus)
                                                            .on_click(move |_, window, cx| {
                                                                let draft = Rule {
                                                                    id: String::new(),
                                                                    name: "Wallpaper RGB Sync"
                                                                        .to_string(),
                                                                    enabled: true,
                                                                    triggers: vec![
                                                                        Trigger::WallpaperChanged,
                                                                    ],
                                                                    action: RgbAction::MatchWallpaper {
                                                                        mode: quick_wp_mode,
                                                                        percent: 100,
                                                                        flow_speed_ms:
                                                                            default_flow_speed_ms(),
                                                                        flow_fps:
                                                                            default_flow_fps(),
                                                                    },
                                                                    device_target:
                                                                        DeviceTarget::All,
                                                                    conditions: vec![],
                                                                    stop_on_match: false,
                                                                    run_on_startup: true,
                                                                    delay_secs: 0,
                                                                    cooldown_secs: 0,
                                                                    group: None,
                                                                    restore_on_exit: false,
                                                                };
                                                                RuleEditorView::open_draft_in_sheet(
                                                                    s_rule.clone(),
                                                                    draft,
                                                                    window,
                                                                    cx,
                                                                );
                                                            }),
                                                    )
                                                },
                                            ),
                                    ),
                            ),
                    ),
            )
            .child(
                // 2-column Hardware Card Grid (Navop + Argus style)
                v_flex()
                    .gap_2p5()
                    .child(micro_label("Hardware", p.text_dim))
                    .child(if devices.is_empty() {
                        div()
                            .px_4()
                            .py_10()
                            .rounded(px(12.))
                            .bg(p.surface)
                            .border_1()
                            .border_dashed()
                            .border_color(p.border_strong)
                            .text_center()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("No RGB devices detected. Check OpenRGB permissions and click Refresh.")
                            .into_any_element()
                    } else if filtered_devices.is_empty() {
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .py_4()
                            .child("No devices match your search.")
                            .into_any_element()
                    } else {
                        v_flex()
                            .gap_3()
                            .children(filtered_devices.chunks(2).enumerate().map(|(row_i, pair)| {
                                let cols: Vec<AnyElement> = pair
                                    .iter()
                                    .map(|dev| {
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .child(self.render_device_card(dev, cx))
                                            .into_any_element()
                                    })
                                    .collect();
                                let odd = pair.len() == 1;
                                h_flex()
                                    .id(("dev-grid-row", row_i))
                                    .gap_3()
                                    .items_start()
                                    .children(cols)
                                    .when(odd, |this| this.child(div().flex_1()))
                            }))
                            .into_any_element()
                    }),
            )
            .child(
                // Profiles grid (Navop card pills)
                v_flex()
                    .gap_2p5()
                    .child(micro_label("Profiles", p.text_dim))
                    .child(if profiles.is_empty() {
                        div()
                            .text_xs()
                            .text_color(p.text_dim)
                            .child("No saved OpenRGB profiles found.")
                            .into_any_element()
                    } else if filtered_profiles.is_empty() {
                        div()
                            .text_xs()
                            .text_color(p.text_dim)
                            .child("No profiles match your search.")
                            .into_any_element()
                    } else {
                        h_flex()
                            .flex_wrap()
                            .gap_2p5()
                            .children(filtered_profiles.into_iter().enumerate().map(|(idx, prof)| {
                                let p_apply = prof.clone();
                                h_flex()
                                    .id(("apply-prof", idx))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap_2p5()
                                    .px_3()
                                    .py_2()
                                    .rounded(px(10.))
                                    .bg(p.surface)
                                    .border_1()
                                    .border_color(p.border)
                                    .hover(move |s| s.border_color(p.border_strong).bg(p.surface_hover))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        execute_action_async(
                                            this.store.clone(),
                                            Some(window.window_handle()),
                                            format!("Profile: {p_apply}"),
                                            "Direct Apply".to_string(),
                                            RgbAction::LoadProfile {
                                                name: p_apply.clone(),
                                            },
                                            DeviceTarget::All,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(26.))
                                            .rounded(px(7.))
                                            .bg(p.accent_soft)
                                            .child(
                                                Icon::new(IconName::Layers)
                                                    .size(px(13.))
                                                    .text_color(p.accent),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(p.text)
                                            .child(prof),
                                    )
                                    .child(
                                        Icon::new(IconName::ArrowRight)
                                            .size(px(12.))
                                            .text_color(p.text_dim),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn render_device_card(&self, dev: &RgbDevice, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let dev_id = dev.id;
        let dev_name = dev.name.clone();
        let name_off = dev_name.clone();
        let zone_count = dev.zones.len();
        let has_multi_zones = zone_count > 1;
        let has_resizable_zero = dev.zones.iter().any(|z| z.is_resizable() && z.leds_count == 0);
        let show_zones_section = has_multi_zones || has_resizable_zero;
        let expanded = self
            .expanded_devices
            .get(&dev_id)
            .copied()
            .unwrap_or(has_resizable_zero);
        let total_leds = dev.total_leds();
        let leds_label = |n: u32| format!("{n} LED{}", if n == 1 { "" } else { "s" });
        let meta = match (has_multi_zones, total_leds > 0) {
            (true, true) => format!("{zone_count} zones · {}", leds_label(total_leds)),
            (true, false) => format!("{zone_count} zones"),
            (false, true) => leds_label(total_leds),
            (false, false) => format!("Device #{dev_id}"),
        };
        let live_hex = dev.zones.iter().find_map(|z| {
            z.current_hex
                .as_deref()
                .filter(|h| !h.eq_ignore_ascii_case("000000"))
        });
        let (tile_bg, tile_border, tile_fg) = match live_hex {
            Some(hex) => {
                let c = hex_to_hsla(hex);
                (c.opacity(0.20), c.opacity(0.32), c)
            }
            None => (p.surface_subtle, p.border, p.text_muted),
        };
        let dev_hex_label = live_hex
            .map(|h| format!("#{h}"))
            .unwrap_or_else(|| "Off".to_string());
        let dev_picker = self.device_pickers.get(&dev_id).cloned();

        let zones: Vec<AnyElement> = if show_zones_section && expanded {
            dev.zones
                .iter()
                .map(|z| self.render_zone_row(dev_id, &dev_name, z, cx).into_any_element())
                .collect()
        } else {
            Vec::new()
        };

        v_flex()
            .id(("dev-card", dev_id as usize))
            .rounded(px(12.))
            .bg(p.surface)
            .border_1()
            .border_color(p.border)
            .hover(move |s| s.border_color(p.border_strong))
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .p_4()
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .flex()
                                    .flex_shrink_0()
                                    .items_center()
                                    .justify_center()
                                    .size(px(38.))
                                    .rounded(px(10.))
                                    .bg(tile_bg)
                                    .border_1()
                                    .border_color(tile_border)
                                    .child(
                                        Icon::new(device_icon(&dev_name))
                                            .size(px(18.))
                                            .text_color(tile_fg),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_semibold()
                                            .truncate()
                                            .text_color(p.text)
                                            .child(dev_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child(meta),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .when_some(dev_picker, |this, picker| {
                                this.child(
                                    ColorPicker::new(&picker)
                                        .xsmall()
                                        .label(dev_hex_label)
                                        .anchor(Anchor::TopRight),
                                )
                            })
                            .child(
                                Button::new(("dev-off", dev_id as usize))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Power)
                                    .tooltip("Turn off device")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.sync_device_and_zone_pickers(
                                            dev_id, None, "000000", window, cx,
                                        );
                                        execute_action_async(
                                            this.store.clone(),
                                            Some(window.window_handle()),
                                            format!("Device: {name_off}"),
                                            "Direct Control".to_string(),
                                            RgbAction::TurnOff,
                                            DeviceTarget::Specific {
                                                ids: vec![dev_id],
                                                zones: vec![],
                                                device_names: vec![],
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .when(show_zones_section, |this| {
                this.child(
                    h_flex()
                        .id(("dev-zones-toggle", dev_id as usize))
                        .cursor_pointer()
                        .justify_between()
                        .items_center()
                        .px_4()
                        .py_2()
                        .border_t_1()
                        .border_color(p.border)
                        .bg(p.surface_subtle.opacity(0.65))
                        .hover(move |s| s.bg(p.surface_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let cur = this
                                .expanded_devices
                                .get(&dev_id)
                                .copied()
                                .unwrap_or(has_resizable_zero);
                            this.expanded_devices.insert(dev_id, !cur);
                            cx.notify();
                        }))
                        .child(micro_label(
                            if has_resizable_zero {
                                format!("{zone_count} zones · setup needed")
                            } else {
                                format!("{zone_count} zones")
                            },
                            if has_resizable_zero {
                                p.accent
                            } else {
                                p.text_dim
                            },
                        ))
                        .child(
                            h_flex()
                                .gap_1()
                                .items_center()
                                .text_xs()
                                .font_medium()
                                .text_color(p.accent)
                                .child(if expanded { "Hide zones" } else { "Show zones" })
                                .child(
                                    Icon::new(if expanded {
                                        IconName::ChevronUp
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .size(px(12.))
                                    .text_color(p.accent),
                                ),
                        ),
                )
            })
            .when(!zones.is_empty(), |this| {
                this.child(
                    v_flex()
                        .border_t_1()
                        .border_color(p.border)
                        .bg(p.surface_subtle)
                        .px_4()
                        .py_2()
                        .gap_1()
                        .children(zones),
                )
            })
    }

    fn render_zone_row(
        &self,
        dev_id: u32,
        dev_name: &str,
        zone: &crate::model::RgbZone,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette(cx);
        let zone_id = zone.id;
        let zone_name = zone.name.clone();
        let dev_label_off = dev_name.to_string();
        let dev_label_resize = dev_name.to_string();
        let z_name_off = zone_name.clone();
        let z_name_resize = zone_name.clone();
        let is_resizable = zone.is_resizable();
        let leds_count = zone.leds_count;
        let leds_min = zone.leds_min;
        let leds_max = zone.leds_max;
        let zero_resizable = leds_count == 0 && is_resizable;
        let is_editing_size = self.editing_zone_size == Some((dev_id, zone_id));
        let zone_picker = self.zone_pickers.get(&(dev_id, zone_id)).cloned();
        let key_base = (dev_id as usize) * 1000 + (zone_id as usize) * 10;
        let live_hex = zone
            .current_hex
            .as_deref()
            .filter(|h| !h.eq_ignore_ascii_case("000000"));
        let zone_dot = live_hex.map(hex_to_hsla).unwrap_or(p.text_dim.opacity(0.4));
        let zone_hex_label = live_hex
            .map(|h| format!("#{h}"))
            .unwrap_or_else(|| "Off".to_string());
        let size_presets: Vec<u32> = [8, 12, 16, 24, 30, 60]
            .into_iter()
            .filter(|&v| v >= leds_min && v <= leds_max)
            .collect();

        v_flex()
            .py_1()
            .gap_1p5()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .min_w_0()
                            .flex_1()
                            .child(div().size(px(7.)).flex_shrink_0().rounded_full().bg(zone_dot))
                            .child(
                                div()
                                    .text_xs()
                                    .font_medium()
                                    .truncate()
                                    .text_color(p.text)
                                    .child(zone_name),
                            )
                            .child(if zero_resizable {
                                Button::new(("zone-set-size", key_base))
                                    .primary()
                                    .outline()
                                    .xsmall()
                                    .icon(IconName::Pencil)
                                    .label("Set LEDs")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.editing_zone_size == Some((dev_id, zone_id)) {
                                            this.editing_zone_size = None;
                                            cx.notify();
                                        } else {
                                            this.open_zone_size_editor(
                                                dev_id, zone_id, leds_count, leds_min, leds_max,
                                                window, cx,
                                            );
                                        }
                                    }))
                                    .into_any_element()
                            } else if is_resizable {
                                Button::new(("zone-edit-size", key_base))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Pencil)
                                    .label(format!(
                                        "{leds_count} LED{}",
                                        if leds_count == 1 { "" } else { "s" }
                                    ))
                                    .tooltip("Resize zone LED count")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.editing_zone_size == Some((dev_id, zone_id)) {
                                            this.editing_zone_size = None;
                                            cx.notify();
                                        } else {
                                            this.open_zone_size_editor(
                                                dev_id, zone_id, leds_count, leds_min, leds_max,
                                                window, cx,
                                            );
                                        }
                                    }))
                                    .into_any_element()
                            } else if leds_count > 0 {
                                div()
                                    .text_size(px(11.))
                                    .text_color(p.text_dim)
                                    .child(format!(
                                        "{leds_count} LED{}",
                                        if leds_count == 1 { "" } else { "s" }
                                    ))
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .flex_shrink_0()
                            .when_some(zone_picker, |this, picker| {
                                this.child(
                                    ColorPicker::new(&picker)
                                        .xsmall()
                                        .label(zone_hex_label)
                                        .anchor(Anchor::TopRight),
                                )
                            })
                            .child(
                                Button::new(("zone-off", key_base))
                                    .ghost()
                                    .xsmall()
                                    .icon(IconName::Power)
                                    .tooltip("Turn off zone")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if zero_resizable {
                                            this.open_zone_size_editor(
                                                dev_id, zone_id, 0, leds_min, leds_max, window, cx,
                                            );
                                            push_toast(
                                                window,
                                                format!("Set LED count for \"{z_name_off}\" first."),
                                                false,
                                                cx,
                                            );
                                            return;
                                        }
                                        this.sync_device_and_zone_pickers(
                                            dev_id,
                                            Some(zone_id),
                                            "000000",
                                            window,
                                            cx,
                                        );
                                        execute_action_async(
                                            this.store.clone(),
                                            Some(window.window_handle()),
                                            format!("{dev_label_off} · {z_name_off}"),
                                            "Zone Off".to_string(),
                                            RgbAction::TurnOff,
                                            DeviceTarget::Specific {
                                                ids: vec![],
                                                zones: vec![ZoneTarget::new(dev_id, zone_id)],
                                                device_names: vec![],
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .when(is_editing_size, |this| {
                let z_lbl = format!("{dev_label_resize} · {z_name_resize}");
                this.child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .flex_wrap()
                        .p_2()
                        .rounded(px(8.))
                        .bg(p.surface)
                        .border_1()
                        .border_color(p.border_strong)
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(p.text_muted)
                                        .child(format!("{leds_min}–{leds_max}:")),
                                )
                                .child(
                                    Button::new(("zsz-m1", key_base))
                                        .outline()
                                        .xsmall()
                                        .label("-1")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.adjust_zone_size_input(
                                                -1, leds_min, leds_max, window, cx,
                                            );
                                        })),
                                )
                                .child(div().w(px(60.)).child(Input::new(&self.zone_size_input).xsmall()))
                                .child(
                                    Button::new(("zsz-p1", key_base))
                                        .outline()
                                        .xsmall()
                                        .label("+1")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.adjust_zone_size_input(
                                                1, leds_min, leds_max, window, cx,
                                            );
                                        })),
                                )
                                .children(size_presets.into_iter().enumerate().map(
                                    |(pi, preset)| {
                                        Button::new(("zsz-pre", key_base + pi))
                                            .ghost()
                                            .xsmall()
                                            .label(preset.to_string())
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_zone_size_input_value(preset, window, cx);
                                            }))
                                    },
                                )),
                        )
                        .child(
                            h_flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    Button::new(("zsz-apply", key_base))
                                        .primary()
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::Check)
                                        .label("Apply")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_zone_size_edit(
                                                dev_id,
                                                zone_id,
                                                leds_min,
                                                leds_max,
                                                z_lbl.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    Button::new(("zsz-cancel", key_base))
                                        .ghost()
                                        .xsmall()
                                        .icon(IconName::X)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.editing_zone_size = None;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
    }
}
