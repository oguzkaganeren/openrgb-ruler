use super::*;

impl RuleEditorView {
    fn render_effect_preview(&self, mode: &str, cx: &Context<Self>) -> impl IntoElement {
        const LED_COUNT: usize = 16;
        let tick = self.preview_tick as f32;
        let scale = (self.brightness.clamp(1, 100) as f32) / 100.0;
        let base_a = crate::model::parse_hex_rgb(&self.color_hex).unwrap_or((6, 182, 212));
        let base_b_raw = self.wave_hex_b_input.read(cx).value().to_string();
        let base_b = crate::model::parse_hex_rgb(&base_b_raw).unwrap_or((236, 72, 153));
        let theme = cx.theme().clone();

        let mix = |a: (u8, u8, u8), b: (u8, u8, u8), t: f32| -> (u8, u8, u8) {
            let t = t.clamp(0.0, 1.0);
            (
                (a.0 as f32 + (b.0 as f32 - a.0 as f32) * t).round() as u8,
                (a.1 as f32 + (b.1 as f32 - a.1 as f32) * t).round() as u8,
                (a.2 as f32 + (b.2 as f32 - a.2 as f32) * t).round() as u8,
            )
        };
        let to_hsla = |rgb: (u8, u8, u8), mult: f32| -> Hsla {
            let r = (rgb.0 as f32 * mult).round().clamp(0.0, 255.0) as u8;
            let g = (rgb.1 as f32 * mult).round().clamp(0.0, 255.0) as u8;
            let b = (rgb.2 as f32 * mult).round().clamp(0.0, 255.0) as u8;
            hex_to_hsla(&crate::model::format_rgb_hex(r, g, b))
        };

        let palette: Vec<(u8, u8, u8)> = self
            .store
            .read(cx)
            .wallpaper_palette
            .as_ref()
            .map(|p| {
                p.colors
                    .iter()
                    .filter_map(|h| crate::model::parse_hex_rgb(h))
                    .collect()
            })
            .filter(|v: &Vec<_>| !v.is_empty())
            .unwrap_or_else(|| vec![(6, 182, 212), (99, 102, 241), (236, 72, 153), (245, 158, 11)]);

        h_flex()
            .w_full()
            .gap_1()
            .p_2()
            .rounded(theme.radius_tokens().md)
            .bg(rgb(0x0B0C10))
            .border_1()
            .border_color(theme.border)
            .children((0..LED_COUNT).map(|i| {
                let phase = i as f32 / LED_COUNT as f32;
                let color = match mode {
                    "breathe" => {
                        let s = 0.08 + 0.92 * ((tick * 0.22).sin() * 0.5 + 0.5);
                        to_hsla(base_a, s * scale)
                    }
                    "flash" => {
                        let on = ((tick as u64) / 4).is_multiple_of(2);
                        to_hsla(base_a, if on { scale } else { 0.05 })
                    }
                    "wave" => {
                        let t = ((tick * 0.14 + phase * std::f32::consts::TAU).sin() * 0.5 + 0.5)
                            .clamp(0.0, 1.0);
                        to_hsla(mix(base_a, base_b, t), scale)
                    }
                    _ => {
                        // wallpaper color flow
                        let n = palette.len() as f32;
                        let pos = (tick * 0.08 + phase * n).rem_euclid(n);
                        let i0 = pos.floor() as usize % palette.len();
                        let i1 = (i0 + 1) % palette.len();
                        let t = pos.fract();
                        to_hsla(mix(palette[i0], palette[i1], t), scale)
                    }
                };
                div()
                    .flex_1()
                    .h(px(10.))
                    .rounded(px(3.))
                    .bg(color)
            }))
    }

    pub(super) fn render_action_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let profiles = store_snap.profiles.clone();
        let devices = store_snap.devices.clone();
        let refreshing = store_snap.hardware_refreshing;
        let wp_palette = store_snap.wallpaper_palette.clone();
        let wp_error = store_snap.wallpaper_error.clone();
        let wp_refreshing = store_snap.wallpaper_refreshing;

        let base_hsla = hex_to_hsla(&self.color_hex);
        let scaled_hsla = hex_scaled_to_hsla(&self.color_hex, self.brightness);
        let (r, g, b) = parse_hex_rgb(&self.color_hex).unwrap_or((99, 102, 241));
        let (sr, sg, sb) = scale_rgb_brightness(r, g, b, self.brightness);
        let scaled_hex = format_rgb_hex(sr, sg, sb);

        v_flex()
            .gap_3p5()
            .child(micro_label("What It Does", p.text_dim))
            .child(
                v_flex()
                    .gap_2()
                    .children(ACTION_TYPES.chunks(6).enumerate().map(|(row_idx, row)| {
                        h_flex()
                            .id(("ed-action-row", row_idx))
                            .gap_2()
                            .children(row.iter().map(|&(idx, label)| {
                                let selected = self.action_tab == idx;
                                v_flex()
                                    .id(("ed-action-pill", idx))
                                    .cursor_pointer()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .justify_center()
                                    .gap_1p5()
                                    .px_2()
                                    .py_2p5()
                                    .rounded(px(10.))
                                    .bg(if selected {
                                        p.accent_soft
                                    } else {
                                        p.surface_subtle
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        p.accent.opacity(0.65)
                                    } else {
                                        p.border
                                    })
                                    .hover(move |s| {
                                        if selected {
                                            s.border_color(p.accent)
                                        } else {
                                            s.bg(p.surface_hover).border_color(p.border_strong)
                                        }
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.action_tab = idx;
                                        this.error_message = None;
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(action_icon(idx))
                                            .size(px(16.))
                                            .text_color(if selected {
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
                                            .text_color(if selected {
                                                p.text
                                            } else {
                                                p.text_muted
                                            })
                                            .child(label),
                                    )
                            }))
                    })),
            )
            .when(self.action_tab == 0, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            Icon::new(IconName::Power)
                                .small()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Turns off LEDs on the targeted OpenRGB devices or RGB zones."),
                        ),
                )
            })
            .when(self.action_tab == 1, |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            ColorPicker::new(&self.color_picker)
                                                .small()
                                                .label(format!("#{}", self.color_hex)),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .px_2()
                                        .py_1()
                                        .rounded(theme.radius_tokens().md)
                                        .bg(theme.secondary.opacity(0.6))
                                        .border_1()
                                        .border_color(theme.border)
                                        .child(
                                            div()
                                                .size(px(14.))
                                                .rounded_full()
                                                .bg(base_hsla)
                                                .border_1()
                                                .border_color(theme.border),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("→"),
                                        )
                                        .child(
                                            div()
                                                .size(px(14.))
                                                .rounded_full()
                                                .bg(scaled_hsla)
                                                .border_1()
                                                .border_color(theme.border),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.foreground)
                                                .child(format!("#{scaled_hex}")),
                                        ),
                                ),
                        )
                        .child(
                            h_flex().gap_1p5().flex_wrap().children(
                                LED_PRESETS.iter().enumerate().map(|(p_idx, &(_, hex))| {
                                    let is_selected = self.color_hex.eq_ignore_ascii_case(hex);
                                    let swatch_color = hex_to_hsla(hex);
                                    div()
                                        .id(("led-preset", p_idx))
                                        .cursor_pointer()
                                        .size(px(24.))
                                        .rounded(theme.radius_tokens().sm)
                                        .bg(swatch_color)
                                        .border_2()
                                        .border_color(if is_selected {
                                            theme.foreground
                                        } else {
                                            theme.border
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.select_preset_color(hex, window, cx);
                                        }))
                                }),
                            ),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.muted_foreground)
                                                .child("Brightness Scaling"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(format!("{}%", self.brightness)),
                                        ),
                                )
                                .child(Slider::new(&self.brightness_slider)),
                        )
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Smooth fade (ms, 0 = instant):"),
                                )
                                .child(div().w(px(88.)).child(Input::new(&self.transition_input).small())),
                        ),
                )
            })
            .when(self.action_tab == 2, |this| {
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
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
                                        .text_color(theme.muted_foreground)
                                        .child("Assign independent colors (or Off) to each RGB header/zone or device:"),
                                )
                                .child(
                                    Button::new("ed-refresh-zones")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
                                        .loading(refreshing)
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
                        .when(!self.zone_rows.is_empty(), |this| {
                            this.child(
                                v_flex().gap_1p5().children(self.zone_rows.iter().map(|row| {
                                    let row_id = row.row_id;
                                    let target_label = match row.zone_id {
                                        Some(zid) => zone_display_label(row.device_id, zid, &devices),
                                        None => devices
                                            .iter()
                                            .find(|d| d.id == row.device_id)
                                            .map(|d| format!("#{} {}", d.id, d.name))
                                            .unwrap_or_else(|| format!("Device #{}", row.device_id)),
                                    };
                                    let badge = match row.zone_id {
                                        Some(zid) => format!("Z{zid}"),
                                        None => "All".to_string(),
                                    };
                                    let picker = row.picker.clone();
                                    let hex_label = format!("#{}", row.hex);
                                    let turn_off = row.turn_off;

                                    h_flex()
                                        .id(("zc-row", row_id))
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .px_2p5()
                                        .py_1p5()
                                        .rounded(theme.radius_tokens().md)
                                        .bg(theme.secondary.opacity(0.28))
                                        .border_1()
                                        .border_color(theme.border)
                                        .child(
                                            h_flex()
                                                .gap_2()
                                                .items_center()
                                                .min_w_0()
                                                .flex_1()
                                                .child(
                                                    div()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(px(5.))
                                                        .bg(p.surface)
                                                        .border_1()
                                                        .border_color(p.border)
                                                        .text_size(px(10.))
                                                        .font_medium()
                                                        .text_color(p.text_muted)
                                                        .child(badge),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_medium()
                                                        .truncate()
                                                        .text_color(theme.foreground)
                                                        .child(target_label),
                                                ),
                                        )
                                        .child(
                                            h_flex()
                                                .gap_1p5()
                                                .items_center()
                                                .when(!turn_off, |this| {
                                                    this.child(
                                                        ColorPicker::new(&picker)
                                                            .xsmall()
                                                            .anchor(Anchor::TopRight)
                                                            .label(hex_label),
                                                    )
                                                })
                                                .when(turn_off, |this| {
                                                    this.child(
                                                        div()
                                                            .px_1p5()
                                                            .py_0p5()
                                                            .rounded(px(5.))
                                                            .bg(p.surface)
                                                            .border_1()
                                                            .border_color(p.border)
                                                            .text_size(px(10.))
                                                            .font_medium()
                                                            .text_color(p.text_dim)
                                                            .child("Off"),
                                                    )
                                                })
                                                .child(
                                                    Button::new(("zc-off-toggle", row_id))
                                                        .outline()
                                                        .xsmall()
                                                        .icon(IconName::Power)
                                                        .label(if turn_off { "Color" } else { "Off" })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Some(r) = this
                                                                    .zone_rows
                                                                    .iter_mut()
                                                                    .find(|r| r.row_id == row_id)
                                                                {
                                                                    r.turn_off = !r.turn_off;
                                                                    cx.notify();
                                                                }
                                                            },
                                                        )),
                                                )
                                                .child(
                                                    Button::new(("zc-remove", row_id))
                                                        .ghost()
                                                        .xsmall()
                                                        .icon(IconName::X)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.zone_rows.retain(|r| {
                                                                    r.row_id != row_id
                                                                });
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        )
                                })),
                            )
                        })
                        .when(devices.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_2p5()
                                    .rounded(theme.radius_tokens().md)
                                    .bg(theme.secondary.opacity(0.2))
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No OpenRGB devices detected yet. Click Refresh to discover devices and RGB headers."),
                            )
                        })
                        .when(!devices.is_empty(), |this| {
                            this.child(
                                v_flex()
                                    .gap_2()
                                    .pt_1()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(theme.muted_foreground)
                                            .child("Click a device or RGB header to add:"),
                                    )
                                    .children(devices.iter().map(|dev| {
                                        let dev_id = dev.id;
                                        let dev_added = self.zone_rows.iter().any(|r| {
                                            r.device_id == dev_id && r.zone_id.is_none()
                                        });
                                        let has_multi_zones = dev.zones.len() > 1;
                                        let dev_default_hex = dev
                                            .zones
                                            .iter()
                                            .find_map(|z| {
                                                z.current_hex
                                                    .as_deref()
                                                    .filter(|h| !h.eq_ignore_ascii_case("000000"))
                                            })
                                            .unwrap_or("6366F1")
                                            .to_string();

                                        v_flex()
                                            .gap_1p5()
                                            .p_2()
                                            .rounded(theme.radius_tokens().md)
                                            .bg(theme.secondary.opacity(0.18))
                                            .border_1()
                                            .border_color(theme.border.opacity(0.7))
                                            .child(
                                                h_flex()
                                                    .justify_between()
                                                    .items_center()
                                                    .gap_2()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .truncate()
                                                            .text_color(theme.foreground)
                                                            .child(format!(
                                                                "#{} {}",
                                                                dev.id, dev.name
                                                            )),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap_1()
                                                            .when(has_multi_zones, |this| {
                                                                this.child(
                                                                    Button::new((
                                                                        "zc-add-all-z",
                                                                        dev_id as usize,
                                                                    ))
                                                                    .outline()
                                                                    .xsmall()
                                                                    .icon(IconName::Plus)
                                                                    .label("All Zones")
                                                                    .on_click(cx.listener(
                                                                        move |this,
                                                                              _,
                                                                              window,
                                                                              cx| {
                                                                            this.add_all_zones_for_device(
                                                                                dev_id,
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                Button::new((
                                                                    "zc-add-dev",
                                                                    dev_id as usize,
                                                                ))
                                                                .outline()
                                                                .xsmall()
                                                                .disabled(dev_added)
                                                                .label(if dev_added {
                                                                    "Added"
                                                                } else if has_multi_zones {
                                                                    "+ Whole"
                                                                } else {
                                                                    "+ Add"
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        this.push_zone_row(
                                                                            dev_id,
                                                                            None,
                                                                            dev_default_hex.clone(),
                                                                            100,
                                                                            false,
                                                                            window,
                                                                            cx,
                                                                        );
                                                                        this.error_message = None;
                                                                        cx.notify();
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            )
                                            .when(has_multi_zones, |this| {
                                                this.child(
                                                    h_flex().flex_wrap().gap_1().children(
                                                        dev.zones.iter().map(|z| {
                                                            let zid = z.id;
                                                            let already =
                                                                self.zone_rows.iter().any(|r| {
                                                                    r.device_id == dev_id
                                                                        && r.zone_id == Some(zid)
                                                                });
                                                            let z_hex = z
                                                                .current_hex
                                                                .as_deref()
                                                                .filter(|h| {
                                                                    !h.eq_ignore_ascii_case(
                                                                        "000000",
                                                                    )
                                                                })
                                                                .unwrap_or("06B6D4")
                                                                .to_string();
                                                            let btn_label = if already {
                                                                format!("✓ {}", z.name)
                                                            } else {
                                                                format!("+ {}", z.name)
                                                            };
                                                            Button::new((
                                                                "zc-add-z",
                                                                (dev_id as usize) * 100
                                                                    + zid as usize,
                                                            ))
                                                            .outline()
                                                            .xsmall()
                                                            .disabled(already)
                                                            .label(btn_label)
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.push_zone_row(
                                                                        dev_id,
                                                                        Some(zid),
                                                                        z_hex.clone(),
                                                                        100,
                                                                        false,
                                                                        window,
                                                                        cx,
                                                                    );
                                                                    this.error_message = None;
                                                                    cx.notify();
                                                                },
                                                            ))
                                                        }),
                                                    ),
                                                )
                                            })
                                    })),
                            )
                        }),
                )
            })
            .when(self.action_tab == 3, |this| {
                let active_mode = self.wallpaper_mode;
                this.child(
                    v_flex()
                        .gap_3()
                        .p_3()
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
                                    v_flex()
                                        .gap_0p5()
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(match &wp_palette {
                                                    Some(p) => format!("Current Wallpaper: {}", p.source_label),
                                                    None => "Desktop Wallpaper Preview".to_string(),
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child(match (&wp_palette, &wp_error) {
                                                    (Some(p), _) => format!(
                                                        "Vibrant #{} · Dominant #{} · {} palette colors",
                                                        p.vibrant,
                                                        p.dominant,
                                                        p.colors.len()
                                                    ),
                                                    (None, Some(err)) => err.clone(),
                                                    (None, None) => "Detecting active desktop wallpaper...".to_string(),
                                                }),
                                        ),
                                )
                                .child(
                                    Button::new("ed-refresh-wp")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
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
                        )
                        .when_some(wp_palette.clone(), |this, palette| {
                            let preview_hexes: Vec<String> = match active_mode {
                                WallpaperColorMode::Vibrant => vec![palette.vibrant.clone()],
                                WallpaperColorMode::Dominant => vec![palette.dominant.clone()],
                                WallpaperColorMode::Palette | WallpaperColorMode::Flow => {
                                    palette.colors.clone()
                                }
                            };
                            this.child(
                                h_flex()
                                    .gap_1p5()
                                    .flex_wrap()
                                    .items_center()
                                    .children(preview_hexes.into_iter().enumerate().map(
                                        |(idx, hex)| {
                                            let swatch_hsla = hex_to_hsla(&hex);
                                            h_flex()
                                                .id(("ed-wp-swatch", idx))
                                                .gap_1p5()
                                                .items_center()
                                                .px_2()
                                                .py_1()
                                                .rounded(theme.radius_tokens().md)
                                                .bg(theme.secondary.opacity(0.45))
                                                .border_1()
                                                .border_color(theme.border)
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
                        })
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_xs()
                                        .font_medium()
                                        .text_color(theme.muted_foreground)
                                        .child("Color Extraction Mode"),
                                )
                                .child(v_flex().gap_1p5().children(
                                    [
                                        [
                                            (
                                                WallpaperColorMode::Vibrant,
                                                "Vibrant",
                                                "Best vivid accent color",
                                            ),
                                            (
                                                WallpaperColorMode::Dominant,
                                                "Dominant",
                                                "Main background hue",
                                            ),
                                        ],
                                        [
                                            (
                                                WallpaperColorMode::Palette,
                                                "Palette",
                                                "Spread colors across zones",
                                            ),
                                            (
                                                WallpaperColorMode::Flow,
                                                "Color Flow",
                                                "Smooth live color transition",
                                            ),
                                        ],
                                    ]
                                    .into_iter()
                                    .enumerate()
                                    .map(|(row_idx, row)| {
                                        h_flex().gap_1p5().children(row.into_iter().enumerate().map(
                                            |(col_idx, (mode, title, desc))| {
                                                let selected = active_mode == mode;
                                                v_flex()
                                                    .id(("ed-wp-mode", row_idx * 2 + col_idx))
                                                    .flex_1()
                                                    .cursor_pointer()
                                                    .gap_0p5()
                                                    .px_2p5()
                                                    .py_2()
                                                    .rounded(theme.radius_tokens().md)
                                                    .bg(if selected {
                                                        theme.primary.opacity(0.14)
                                                    } else {
                                                        theme.secondary.opacity(0.24)
                                                    })
                                                    .border_1()
                                                    .border_color(if selected {
                                                        theme.primary
                                                    } else {
                                                        theme.border
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.wallpaper_mode = mode;
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_semibold()
                                                            .text_color(theme.foreground)
                                                            .child(title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(theme.muted_foreground)
                                                            .child(desc),
                                                    )
                                            },
                                        ))
                                    }),
                                )),
                        )
                        .child(
                            v_flex()
                                .gap_1p5()
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.muted_foreground)
                                                .child("Brightness Scaling"),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_semibold()
                                                .text_color(theme.foreground)
                                                .child(format!("{}%", self.brightness)),
                                        ),
                                )
                                .child(Slider::new(&self.brightness_slider)),
                        )
                        .when(active_mode == WallpaperColorMode::Flow, |this| {
                            this.child(self.render_effect_preview("flow", cx)).child(
                                h_flex()
                                    .gap_4()
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child("ms / color:"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(84.))
                                                    .child(Input::new(&self.flow_speed_input).small()),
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
                                                    .child("FPS (1–60):"),
                                            )
                                            .child(
                                                div()
                                                    .w(px(68.))
                                                    .child(Input::new(&self.flow_fps_input).small()),
                                            ),
                                    ),
                            )
                        }),
                )
            })
            .when(self.action_tab == 4, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .child(
                            h_flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Select an OpenRGB profile:"),
                                )
                                .child(
                                    Button::new("ed-refresh-profiles")
                                        .outline()
                                        .xsmall()
                                        .icon(IconName::RefreshCw)
                                        .label("Refresh")
                                        .loading(refreshing)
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
                        .when(profiles.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_3()
                                    .rounded(theme.radius_tokens().md)
                                    .bg(theme.background)
                                    .border_1()
                                    .border_color(theme.border)
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("No OpenRGB profiles found. Save a profile in OpenRGB first, then click Refresh."),
                            )
                        })
                        .children(profiles.into_iter().enumerate().map(|(idx, prof)| {
                            let selected = prof == self.selected_profile;
                            let p_clone = prof.clone();
                            h_flex()
                                .id(("ed-prof-row", idx))
                                .cursor_pointer()
                                .items_center()
                                .gap_2()
                                .px_3()
                                .py_2()
                                .rounded(theme.radius_tokens().md)
                                .bg(if selected {
                                    theme.primary.opacity(0.14)
                                } else {
                                    theme.background
                                })
                                .border_1()
                                .border_color(if selected {
                                    theme.primary
                                } else {
                                    theme.border
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.selected_profile = p_clone.clone();
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(IconName::Layers)
                                        .xsmall()
                                        .text_color(if selected {
                                            theme.primary
                                        } else {
                                            theme.muted_foreground
                                        }),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_medium()
                                        .text_color(theme.foreground)
                                        .child(prof),
                                )
                        })),
                )
            })
            .when(self.action_tab == 5, |this| {
                this.child(
                    h_flex()
                        .gap_2p5()
                        .items_center()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            Icon::new(IconName::RefreshCw)
                                .small()
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("Restores the controller modes and LED colors captured right before the previous action ran (requires OpenRGB SDK server)."),
                        ),
                )
            })
            .when(self.action_tab == 6, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(div().flex_1().child(Input::new(&self.mode_name_input).small()))
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Speed %:"),
                                        )
                                        .child(
                                            div()
                                                .w(px(72.))
                                                .child(Input::new(&self.mode_speed_input).small()),
                                        ),
                                ),
                        )
                        .child(h_flex().flex_wrap().gap_1().children(
                            MODE_PRESETS.iter().enumerate().map(|(i, &preset)| {
                                Button::new(("mode-preset", i))
                                    .outline()
                                    .xsmall()
                                    .label(preset)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.mode_name_input.update(cx, |input, cx| {
                                            input.set_value(preset.to_string(), window, cx);
                                        });
                                        cx.notify();
                                    }))
                            }),
                        ))
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .child(
                                    Checkbox::new("mode-use-color")
                                        .checked(self.mode_use_color)
                                        .label("Include custom color")
                                        .on_change(cx.listener(|this, next: &bool, _, cx| {
                                            this.mode_use_color = *next;
                                            cx.notify();
                                        })),
                                )
                                .when(self.mode_use_color, |this| {
                                    this.child(
                                        ColorPicker::new(&self.color_picker)
                                            .small()
                                            .label(format!("#{}", self.color_hex)),
                                    )
                                }),
                        ),
                )
            })
            .when(self.action_tab == 7, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    ColorPicker::new(&self.color_picker)
                                        .small()
                                        .label(format!("#{}", self.color_hex)),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Pulses:"),
                                        )
                                        .child(
                                            div()
                                                .w(px(64.))
                                                .child(Input::new(&self.flash_count_input).small()),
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
                                                .child("Duration (ms):"),
                                        )
                                        .child(
                                            div()
                                                .w(px(80.))
                                                .child(Input::new(&self.flash_duration_input).small()),
                                        ),
                                ),
                        )
                        .child(self.render_effect_preview("flash", cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Flashes the chosen color briefly and automatically restores the previous RGB state."),
                        ),
                )
            })
            .when(self.action_tab == 8, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    ColorPicker::new(&self.color_picker)
                                        .small()
                                        .label(format!("#{}", self.color_hex)),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Cycle (ms):"),
                                        )
                                        .child(
                                            div()
                                                .w(px(84.))
                                                .child(Input::new(&self.breathe_period_input).small()),
                                        ),
                                ),
                        )
                        .child(self.render_effect_preview("breathe", cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Smooth software-driven breathing pulse that works even on devices without hardware Breathing mode."),
                        ),
                )
            })
            .when(self.action_tab == 9, |this| {
                this.child(
                    v_flex()
                        .gap_2p5()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_3()
                                .items_center()
                                .flex_wrap()
                                .child(
                                    ColorPicker::new(&self.color_picker)
                                        .small()
                                        .label(format!("#{}", self.color_hex)),
                                )
                                .child(
                                    h_flex()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.muted_foreground)
                                                .child("Color B:"),
                                        )
                                        .child(
                                            div()
                                                .w(px(90.))
                                                .child(Input::new(&self.wave_hex_b_input).small()),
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
                                                .child("Cycle (ms):"),
                                        )
                                        .child(
                                            div()
                                                .w(px(84.))
                                                .child(Input::new(&self.breathe_period_input).small()),
                                        ),
                                ),
                        )
                        .child(self.render_effect_preview("wave", cx))
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Smoothly cycles between two colors via the persistent SDK worker."),
                        ),
                )
            })
            .when(self.action_tab == 10, |this| {
                this.child(
                    div()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Maps system battery capacity (/sys/class/power_supply/BAT*) from red (0%) → amber (50%) → green (100%)."),
                )
            })
            .when(self.action_tab == 11, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .p_3()
                        .rounded(px(10.))
                        .bg(p.surface_subtle)
                        .border_1()
                        .border_color(p.border)
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child("Sample interval (ms):"),
                                )
                                .child(
                                    div()
                                        .w(px(88.))
                                        .child(Input::new(&self.ambient_interval_input).small()),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child("Samples screen average color using `grim` (Wayland) or ImageMagick `import` (X11)."),
                        ),
                )
            })
    }

}
