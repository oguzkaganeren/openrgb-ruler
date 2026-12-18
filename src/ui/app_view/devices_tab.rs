use super::*;

impl AppView {
    pub(super) fn render_devices_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let openrgb_ok = store_snap.openrgb_available;
        let refreshing = store_snap.hardware_refreshing;
        let devices = store_snap.devices.clone();
        let profiles = store_snap.profiles.clone();
        let wp_palette = store_snap.wallpaper_palette.clone();
        let wp_error = store_snap.wallpaper_error.clone();
        let wp_refreshing = store_snap.wallpaper_refreshing;
        let quick_wp_mode = self.quick_wallpaper_mode;
        let flow_active = openrgb::is_color_flow_active();
        let quick_wp_mode_idx = match quick_wp_mode {
            WallpaperColorMode::Vibrant => 0,
            WallpaperColorMode::Dominant => 1,
            WallpaperColorMode::Palette => 2,
            WallpaperColorMode::Flow => 3,
        };

        v_flex()
            .size_full()
            .p_6()
            .gap_5()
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
                                    .child("Devices & Profiles"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Inspect connected OpenRGB hardware, assign custom colors per device or RGB zone, or apply saved profiles directly."),
                            ),
                    )
                    .child(
                        Button::new("refresh-hw-btn")
                            .outline()
                            .icon(IconName::RefreshCw)
                            .label(if refreshing {
                                "Refreshing..."
                            } else {
                                "Refresh Hardware"
                            })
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
                        .p_3()
                        .rounded(theme.radius_tokens().lg)
                        .bg(theme.danger.opacity(0.14))
                        .border_1()
                        .border_color(theme.danger)
                        .child(Icon::new(IconName::CircleX).small().text_color(theme.danger))
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.foreground)
                                .child("OpenRGB CLI binary was not found in PATH. Install OpenRGB and make sure `openrgb` is available."),
                        ),
                )
            })
            .child(
                v_flex()
                    .id("devices-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_6()
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_semibold()
                                                    .text_color(theme.muted_foreground)
                                                    .child("WALLPAPER COLOR SYNC"),
                                            )
                                            .when_some(wp_palette.as_ref(), |this, p| {
                                                this.child(
                                                    Tag::secondary()
                                                        .xsmall()
                                                        .child(p.source_label.clone()),
                                                )
                                            })
                                            .when(flow_active, |this| {
                                                this.child(
                                                    Tag::success().outline().xsmall().child("Flowing"),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .when(flow_active, |this| {
                                                this.child(
                                                    Button::new("dev-stop-flow")
                                                        .outline()
                                                        .xsmall()
                                                        .icon(IconName::Pause)
                                                        .label("Stop Flow")
                                                        .on_click(cx.listener(|_, _, window, cx| {
                                                            openrgb::stop_color_flow();
                                                            push_toast(
                                                                window,
                                                                "Stopped wallpaper color flow",
                                                                false,
                                                                cx,
                                                            );
                                                            cx.notify();
                                                        })),
                                                )
                                            })
                                            .child(
                                                Button::new("dev-refresh-wp")
                                                    .ghost()
                                                    .xsmall()
                                                    .icon(IconName::RefreshCw)
                                                    .label("Refresh Wallpaper")
                                                    .loading(wp_refreshing)
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        refresh_wallpaper_async(
                                                            this.store.clone(),
                                                            Some(window.window_handle()),
                                                            true,
                                                            cx,
                                                        );
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap_3()
                                    .p_3p5()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .flex_wrap()
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .text_sm()
                                                            .font_semibold()
                                                            .text_color(theme.foreground)
                                                            .child("Match LEDs to Desktop Background"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(match (&wp_palette, &wp_error) {
                                                                (Some(p), _) => format!(
                                                                    "Extracted {} colors (Vibrant #{} · Dominant #{}). Click any swatch to apply, or sync all devices.",
                                                                    p.colors.len(),
                                                                    p.vibrant,
                                                                    p.dominant
                                                                ),
                                                                (None, Some(err)) => err.clone(),
                                                                (None, None) => "Scanning active desktop wallpaper...".to_string(),
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_2()
                                                    .items_center()
                                                    .child(
                                                        TabBar::new("quick-wp-mode-tabs")
                                                            .segmented()
                                                            .xsmall()
                                                            .selected_index(quick_wp_mode_idx)
                                                            .on_click(cx.listener(
                                                                |this, ix: &usize, _, cx| {
                                                                    this.quick_wallpaper_mode =
                                                                        match *ix {
                                                                            1 => WallpaperColorMode::Dominant,
                                                                            2 => WallpaperColorMode::Palette,
                                                                            3 => WallpaperColorMode::Flow,
                                                                            _ => WallpaperColorMode::Vibrant,
                                                                        };
                                                                    let mut s = this.store.read(cx).settings.clone();
                                                                    s.wallpaper_mode = this.quick_wallpaper_mode;
                                                                    save_settings_async(this.store.clone(), s, cx);
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child(Tab::new().label("Vibrant"))
                                                            .child(Tab::new().label("Dominant"))
                                                            .child(Tab::new().label("Palette"))
                                                            .child(Tab::new().label("Flow")),
                                                    )
                                                    .child(
                                                        Button::new("quick-wp-sync-btn")
                                                            .primary()
                                                            .small()
                                                            .icon(IconName::Sparkles)
                                                            .label("Sync LEDs")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    execute_action_async(
                                                                        this.store.clone(),
                                                                        Some(window.window_handle()),
                                                                        "Wallpaper Sync".to_string(),
                                                                        "Direct Control".to_string(),
                                                                        RgbAction::MatchWallpaper {
                                                                            mode: quick_wp_mode,
                                                                            percent: 100,
                                                                            flow_speed_ms: default_flow_speed_ms(),
                                                                            flow_fps: default_flow_fps(),
                                                                        },
                                                                        DeviceTarget::All,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        Button::new("quick-wp-rule-btn")
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Plus)
                                                            .label("Auto-Sync Rule")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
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
                                                                            flow_speed_ms: default_flow_speed_ms(),
                                                                            flow_fps: default_flow_fps(),
                                                                        },
                                                                        device_target:
                                                                            DeviceTarget::All,
                                                                        conditions: vec![],
                                                                        stop_on_match: false,
                                                                        run_on_startup: true,
                                                                        delay_secs: 0,
                                                                        cooldown_secs: 0,
                                                                    };
                                                                    RuleEditorView::open_draft_in_sheet(
                                                                        this.store.clone(),
                                                                        draft,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when_some(wp_palette.clone(), |this, palette| {
                                        let active_single = match quick_wp_mode {
                                            WallpaperColorMode::Vibrant => Some(palette.vibrant.clone()),
                                            WallpaperColorMode::Dominant => Some(palette.dominant.clone()),
                                            WallpaperColorMode::Palette | WallpaperColorMode::Flow => None,
                                        };
                                        this.child(
                                            h_flex()
                                                .gap_1p5()
                                                .flex_wrap()
                                                .items_center()
                                                .children(palette.colors.into_iter().enumerate().map(
                                                    |(idx, hex)| {
                                                        let hex_click = hex.clone();
                                                        let is_highlighted = match &active_single {
                                                            Some(target_hex) => {
                                                                target_hex.eq_ignore_ascii_case(&hex)
                                                            }
                                                            None => true,
                                                        };
                                                        let swatch_hsla = hex_to_hsla(&hex);
                                                        h_flex()
                                                            .id(("dev-wp-swatch", idx))
                                                            .cursor_pointer()
                                                            .gap_1p5()
                                                            .items_center()
                                                            .px_2()
                                                            .py_1()
                                                            .rounded(theme.radius_tokens().md)
                                                            .bg(if is_highlighted {
                                                                theme.primary.opacity(0.12)
                                                            } else {
                                                                theme.background
                                                            })
                                                            .border_1()
                                                            .border_color(if is_highlighted {
                                                                theme.primary.opacity(0.75)
                                                            } else {
                                                                theme.border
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
                                                            .child(
                                                                div()
                                                                    .size(px(14.))
                                                                    .rounded_full()
                                                                    .bg(swatch_hsla)
                                                                    .border_1()
                                                                    .border_color(theme.border),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .font_medium()
                                                                    .text_color(theme.foreground)
                                                                    .child(format!("#{hex}")),
                                                            )
                                                    },
                                                )),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.muted_foreground)
                                            .child("CONNECTED DEVICES"),
                                    )
                                    .child(
                                        Tag::secondary().xsmall().child(devices.len().to_string()),
                                    ),
                            )
                            .when(devices.is_empty(), |this| {
                                this.child(
                                    div()
                                        .p_6()
                                        .rounded(theme.radius_tokens().lg)
                                        .bg(theme.secondary.opacity(0.25))
                                        .border_1()
                                        .border_dashed()
                                        .border_color(theme.border)
                                        .text_center()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("No RGB devices detected. Ensure OpenRGB has device permissions (udev rules), then click Refresh Hardware."),
                                )
                            })
                            .children(devices.into_iter().map(|dev| {
                                let dev_id = dev.id;
                                let dev_name = dev.name.clone();
                                let name_off = dev_name.clone();
                                let zone_count = dev.zones.len();
                                let has_multi_zones = zone_count > 1;
                                let has_resizable_zero = dev
                                    .zones
                                    .iter()
                                    .any(|z| z.is_resizable() && z.leds_count == 0);
                                let show_zones_section = has_multi_zones || has_resizable_zero;
                                let expanded = self
                                    .expanded_devices
                                    .get(&dev_id)
                                    .copied()
                                    .unwrap_or(show_zones_section);
                                let total_leds = dev.total_leds();
                                let subtitle = if has_multi_zones && total_leds > 0 {
                                    format!(
                                        "OpenRGB device index {dev_id} · {zone_count} zones · {total_leds} LEDs"
                                    )
                                } else if has_multi_zones {
                                    format!("OpenRGB device index {dev_id} · {zone_count} zones")
                                } else if total_leds > 0 {
                                    format!("OpenRGB device index {dev_id} · {total_leds} LEDs")
                                } else {
                                    format!("OpenRGB device index {dev_id}")
                                };
                                let dev_picker = self.device_pickers.get(&dev_id).cloned();

                                v_flex()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_3()
                                            .p_3()
                                            .child(
                                                h_flex()
                                                    .gap_3()
                                                    .items_center()
                                                    .min_w_0()
                                                    .flex_1()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .size(px(34.))
                                                            .rounded(theme.radius_tokens().md)
                                                            .bg(theme.primary.opacity(0.15))
                                                            .text_xs()
                                                            .font_bold()
                                                            .text_color(theme.primary)
                                                            .child(format!("#{dev_id}")),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .min_w_0()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_semibold()
                                                                    .truncate()
                                                                    .text_color(theme.foreground)
                                                                    .child(dev_name.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(
                                                                        theme.muted_foreground,
                                                                    )
                                                                    .child(subtitle),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .when(has_multi_zones, |this| {
                                                        this.child(
                                                            Button::new((
                                                                "dev-toggle-zones",
                                                                dev_id as usize,
                                                            ))
                                                            .ghost()
                                                            .xsmall()
                                                            .icon(if expanded {
                                                                IconName::ChevronUp
                                                            } else {
                                                                IconName::ChevronDown
                                                            })
                                                            .label(format!("{zone_count} Zones"))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    let cur = this
                                                                        .expanded_devices
                                                                        .get(&dev_id)
                                                                        .copied()
                                                                        .unwrap_or(true);
                                                                    this.expanded_devices
                                                                        .insert(dev_id, !cur);
                                                                    cx.notify();
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .children(
                                                        [
                                                            (0usize, "EF4444"),
                                                            (1usize, "06B6D4"),
                                                            (2usize, "8B5CF6"),
                                                            (3usize, "FFFFFF"),
                                                        ]
                                                        .into_iter()
                                                        .map(|(dot_i, hex)| {
                                                            let n = dev_name.clone();
                                                            div()
                                                                .id((
                                                                    "dev-dot",
                                                                    (dev_id as usize) * 10 + dot_i,
                                                                ))
                                                                .cursor_pointer()
                                                                .size(px(22.))
                                                                .rounded_full()
                                                                .bg(hex_to_hsla(hex))
                                                                .border_1()
                                                                .border_color(theme.border)
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.sync_device_and_zone_pickers(
                                                                            dev_id, None, hex,
                                                                            window, cx,
                                                                        );
                                                                        execute_action_async(
                                                                            this.store.clone(),
                                                                            Some(window.window_handle()),
                                                                            format!("Device: {n}"),
                                                                            "Direct Color Test"
                                                                                .to_string(),
                                                                            RgbAction::SetColor {
                                                                                hex: hex
                                                                                    .to_string(),
                                                                                percent: 100,
                                                                                transition_ms: 0,
                                                                            },
                                                                            DeviceTarget::Specific {
                                                                                ids: vec![dev_id],
                                                                                zones: vec![],
                                                                                device_names: vec![],
                                                                            },
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                        }),
                                                    )
                                                    .when_some(dev_picker, |this, picker| {
                                                        this.child(
                                                            ColorPicker::new(&picker)
                                                                .xsmall()
                                                                .anchor(Anchor::TopRight),
                                                        )
                                                    })
                                                    .child(
                                                        Button::new(("dev-off", dev_id as usize))
                                                            .outline()
                                                            .small()
                                                            .icon(IconName::Power)
                                                            .label("Off")
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.sync_device_and_zone_pickers(
                                                                        dev_id, None, "000000",
                                                                        window, cx,
                                                                    );
                                                                    execute_action_async(
                                                                        this.store.clone(),
                                                                        Some(window.window_handle()),
                                                                        format!(
                                                                            "Device: {name_off}"
                                                                        ),
                                                                        "Direct Control"
                                                                            .to_string(),
                                                                        RgbAction::TurnOff,
                                                                        DeviceTarget::Specific {
                                                                            ids: vec![dev_id],
                                                                            zones: vec![],
                                                                            device_names: vec![],
                                                                        },
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    )
                                    .when(show_zones_section && expanded, |this| {
                                        this.child(Separator::horizontal()).child(
                                            v_flex()
                                                .px_3()
                                                .py_2p5()
                                                .gap_1p5()
                                                .bg(theme.background.opacity(0.45))
                                                .rounded_b(theme.radius_tokens().lg)
                                                .children(dev.zones.into_iter().map(|zone| {
                                                    let zone_id = zone.id;
                                                    let zone_name = zone.name.clone();
                                                    let dev_label_dot = dev_name.clone();
                                                    let dev_label_off = dev_name.clone();
                                                    let dev_label_resize = dev_name.clone();
                                                    let z_name_off = zone_name.clone();
                                                    let z_name_resize = zone_name.clone();
                                                    let is_resizable = zone.is_resizable();
                                                    let leds_count = zone.leds_count;
                                                    let leds_min = zone.leds_min;
                                                    let leds_max = zone.leds_max;
                                                    let zero_resizable =
                                                        leds_count == 0 && is_resizable;
                                                    let is_editing_size = self.editing_zone_size
                                                        == Some((dev_id, zone_id));
                                                    let zone_picker = self
                                                        .zone_pickers
                                                        .get(&(dev_id, zone_id))
                                                        .cloned();
                                                    let key_base = (dev_id as usize) * 1000
                                                        + (zone_id as usize) * 10;

                                                    let size_presets: Vec<u32> = [8, 12, 16, 24, 30, 60]
                                                        .into_iter()
                                                        .filter(|&p| p >= leds_min && p <= leds_max)
                                                        .collect();

                                                    v_flex()
                                                        .gap_2()
                                                        .px_2p5()
                                                        .py_1p5()
                                                        .rounded(theme.radius_tokens().md)
                                                        .bg(theme.secondary.opacity(0.22))
                                                        .border_1()
                                                        .border_color(if is_editing_size {
                                                            theme.primary.opacity(0.8)
                                                        } else {
                                                            theme.border.opacity(0.7)
                                                        })
                                                        .child(
                                                            h_flex()
                                                                .items_center()
                                                                .justify_between()
                                                                .gap_3()
                                                                .child(
                                                                    h_flex()
                                                                        .gap_2()
                                                                        .items_center()
                                                                        .min_w_0()
                                                                        .flex_1()
                                                                        .child(
                                                                            div()
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .px_1p5()
                                                                                .py_0p5()
                                                                                .rounded(
                                                                                    theme
                                                                                        .radius_tokens()
                                                                                        .sm,
                                                                                )
                                                                                .bg(theme.secondary)
                                                                                .text_xs()
                                                                                .font_semibold()
                                                                                .text_color(
                                                                                    theme
                                                                                        .muted_foreground,
                                                                                )
                                                                                .child(format!(
                                                                                    "Z{zone_id}"
                                                                                )),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .text_xs()
                                                                                .font_medium()
                                                                                .truncate()
                                                                                .text_color(
                                                                                    theme.foreground,
                                                                                )
                                                                                .child(
                                                                                    zone_name
                                                                                        .clone(),
                                                                                ),
                                                                        )
                                                                        .child(if zero_resizable {
                                                                            Button::new((
                                                                                "zone-set-size",
                                                                                key_base,
                                                                            ))
                                                                            .primary()
                                                                            .outline()
                                                                            .xsmall()
                                                                            .icon(IconName::Pencil)
                                                                            .label("0 LEDs · Set Size")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if this.editing_zone_size
                                                                                        == Some((dev_id, zone_id))
                                                                                    {
                                                                                        this.editing_zone_size = None;
                                                                                        cx.notify();
                                                                                    } else {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            leds_count,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                },
                                                                            ))
                                                                            .into_any_element()
                                                                        } else if is_resizable {
                                                                            Button::new((
                                                                                "zone-edit-size",
                                                                                key_base,
                                                                            ))
                                                                            .ghost()
                                                                            .xsmall()
                                                                            .icon(IconName::Pencil)
                                                                            .label(format!(
                                                                                "{leds_count} LED{}",
                                                                                if leds_count == 1 {
                                                                                    ""
                                                                                } else {
                                                                                    "s"
                                                                                }
                                                                            ))
                                                                            .tooltip("Resize zone LED count")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if this.editing_zone_size
                                                                                        == Some((dev_id, zone_id))
                                                                                    {
                                                                                        this.editing_zone_size = None;
                                                                                        cx.notify();
                                                                                    } else {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            leds_count,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
                                                                                        );
                                                                                    }
                                                                                },
                                                                            ))
                                                                            .into_any_element()
                                                                        } else if leds_count > 0 {
                                                                            Tag::secondary()
                                                                                .xsmall()
                                                                                .child(format!(
                                                                                    "{leds_count} LED{}",
                                                                                    if leds_count == 1
                                                                                    {
                                                                                        ""
                                                                                    } else {
                                                                                        "s"
                                                                                    }
                                                                                ))
                                                                                .into_any_element()
                                                                        } else {
                                                                            Tag::secondary()
                                                                                .xsmall()
                                                                                .child("Zone")
                                                                                .into_any_element()
                                                                        }),
                                                                )
                                                                .child(
                                                                    h_flex()
                                                                        .gap_1p5()
                                                                        .items_center()
                                                                        .children(
                                                                            [
                                                                                (0usize, "EF4444"),
                                                                                (1usize, "06B6D4"),
                                                                                (2usize, "8B5CF6"),
                                                                                (3usize, "FFFFFF"),
                                                                            ]
                                                                            .into_iter()
                                                                            .map(|(dot_i, hex)| {
                                                                                let dn =
                                                                                    dev_label_dot
                                                                                        .clone();
                                                                                let zn = zone_name
                                                                                    .clone();
                                                                                div()
                                                                                    .id((
                                                                                        "zone-dot",
                                                                                        key_base
                                                                                            + dot_i,
                                                                                    ))
                                                                                    .cursor_pointer()
                                                                                    .size(px(18.))
                                                                                    .rounded_full()
                                                                                    .bg(hex_to_hsla(
                                                                                        hex,
                                                                                    ))
                                                                                    .border_1()
                                                                                    .border_color(
                                                                                        theme.border,
                                                                                    )
                                                                                    .on_click(cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              window,
                                                                                              cx| {
                                                                                            if zero_resizable {
                                                                                                this.open_zone_size_editor(
                                                                                                    dev_id,
                                                                                                    zone_id,
                                                                                                    0,
                                                                                                    leds_min,
                                                                                                    leds_max,
                                                                                                    window,
                                                                                                    cx,
                                                                                                );
                                                                                                push_toast(
                                                                                                    window,
                                                                                                    format!("Set LED count for \"{zn}\" first, then choose a color."),
                                                                                                    false,
                                                                                                    cx,
                                                                                                );
                                                                                                return;
                                                                                            }
                                                                                            this.sync_device_and_zone_pickers(
                                                                                                dev_id,
                                                                                                Some(zone_id),
                                                                                                hex,
                                                                                                window,
                                                                                                cx,
                                                                                            );
                                                                                            execute_action_async(
                                                                                                this.store.clone(),
                                                                                                Some(window.window_handle()),
                                                                                                format!("{dn} · {zn}"),
                                                                                                "Zone Color".to_string(),
                                                                                                RgbAction::SetColor {
                                                                                                    hex: hex.to_string(),
                                                                                                    percent: 100,
                                                                                                    transition_ms: 0,
                                                                                                },
                                                                                                DeviceTarget::Specific {
                                                                                                    ids: vec![],
                                                                                                    zones: vec![ZoneTarget::new(
                                                                                                        dev_id,
                                                                                                        zone_id,
                                                                                                    )],
                                                                                                    device_names: vec![],
                                                                                                },
                                                                                                cx,
                                                                                            );
                                                                                        },
                                                                                    ))
                                                                            }),
                                                                        )
                                                                        .when_some(
                                                                            zone_picker,
                                                                            |this, picker| {
                                                                                this.child(
                                                                                    ColorPicker::new(
                                                                                        &picker,
                                                                                    )
                                                                                    .xsmall()
                                                                                    .anchor(
                                                                                        Anchor::TopRight,
                                                                                    ),
                                                                                )
                                                                            },
                                                                        )
                                                                        .child(
                                                                            Button::new((
                                                                                "zone-off",
                                                                                key_base,
                                                                            ))
                                                                            .outline()
                                                                            .xsmall()
                                                                            .icon(IconName::Power)
                                                                            .label("Off")
                                                                            .on_click(cx.listener(
                                                                                move |this,
                                                                                      _,
                                                                                      window,
                                                                                      cx| {
                                                                                    if zero_resizable {
                                                                                        this.open_zone_size_editor(
                                                                                            dev_id,
                                                                                            zone_id,
                                                                                            0,
                                                                                            leds_min,
                                                                                            leds_max,
                                                                                            window,
                                                                                            cx,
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
                                                                                        format!(
                                                                                            "{dev_label_off} · {z_name_off}"
                                                                                        ),
                                                                                        "Zone Off"
                                                                                            .to_string(),
                                                                                        RgbAction::TurnOff,
                                                                                        DeviceTarget::Specific {
                                                                                            ids: vec![],
                                                                                            zones: vec![ZoneTarget::new(
                                                                                                dev_id,
                                                                                                zone_id,
                                                                                            )],
                                                                                            device_names: vec![],
                                                                                        },
                                                                                        cx,
                                                                                    );
                                                                                },
                                                                            )),
                                                                        ),
                                                                ),
                                                        )
                                                        .when(is_editing_size, |this| {
                                                            let z_lbl = format!(
                                                                "{dev_label_resize} · {z_name_resize}"
                                                            );
                                                            this.child(Separator::horizontal())
                                                                .child(
                                                                    h_flex()
                                                                        .items_center()
                                                                        .justify_between()
                                                                        .gap_2()
                                                                        .flex_wrap()
                                                                        .child(
                                                                            h_flex()
                                                                                .items_center()
                                                                                .gap_1()
                                                                                .child(
                                                                                    div()
                                                                                        .text_xs()
                                                                                        .text_color(
                                                                                            theme.muted_foreground,
                                                                                        )
                                                                                        .child(format!(
                                                                                            "LEDs ({leds_min}–{leds_max}):"
                                                                                        )),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-m10", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("-10")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(-10, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-m1", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("-1")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(-1, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    div()
                                                                                        .w(px(68.))
                                                                                        .child(
                                                                                            Input::new(
                                                                                                &self.zone_size_input,
                                                                                            )
                                                                                            .xsmall(),
                                                                                        ),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-p1", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("+1")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(1, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .child(
                                                                                    Button::new(("zsz-p10", key_base))
                                                                                        .outline()
                                                                                        .xsmall()
                                                                                        .label("+10")
                                                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                                                            this.adjust_zone_size_input(10, leds_min, leds_max, window, cx);
                                                                                        })),
                                                                                )
                                                                                .children(
                                                                                    size_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                                                        Button::new(("zsz-pre", key_base + pi))
                                                                                            .ghost()
                                                                                            .xsmall()
                                                                                            .label(preset.to_string())
                                                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                                                this.set_zone_size_input_value(preset, window, cx);
                                                                                            }))
                                                                                    }),
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            h_flex()
                                                                                .items_center()
                                                                                .gap_1()
                                                                                .child(
                                                                                    Button::new(("zsz-apply", key_base))
                                                                                        .primary()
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
                                                })),
                                        )
                                    })
                            })),
                    )
                    .child(
                        v_flex()
                            .gap_2p5()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_semibold()
                                            .text_color(theme.muted_foreground)
                                            .child("OPENRGB PROFILES"),
                                    )
                                    .child(
                                        Tag::secondary().xsmall().child(profiles.len().to_string()),
                                    ),
                            )
                            .when(profiles.is_empty(), |this| {
                                this.child(
                                    div()
                                        .p_5()
                                        .rounded(theme.radius_tokens().lg)
                                        .bg(theme.secondary.opacity(0.25))
                                        .border_1()
                                        .border_dashed()
                                        .border_color(theme.border)
                                        .text_center()
                                        .text_sm()
                                        .text_color(theme.muted_foreground)
                                        .child("No saved OpenRGB profiles found. Create profiles in OpenRGB to apply or automate them here."),
                                )
                            })
                            .children(profiles.into_iter().enumerate().map(|(idx, prof)| {
                                let p_apply = prof.clone();
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_3()
                                    .p_3()
                                    .rounded(theme.radius_tokens().lg)
                                    .bg(theme.secondary.opacity(0.28))
                                    .border_1()
                                    .border_color(theme.border)
                                    .child(
                                        h_flex()
                                            .gap_2p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(32.))
                                                    .rounded(theme.radius_tokens().md)
                                                    .bg(theme.primary.opacity(0.15))
                                                    .child(
                                                        Icon::new(IconName::Layers)
                                                            .small()
                                                            .text_color(theme.primary),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .text_color(theme.foreground)
                                                    .child(prof),
                                            ),
                                    )
                                    .child(
                                        Button::new(("apply-prof", idx))
                                            .outline()
                                            .small()
                                            .icon(IconName::Play)
                                            .label("Apply Profile")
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
                                            })),
                                    )
                            })),
                    ),
            )
    }

}
