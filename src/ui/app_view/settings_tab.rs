use super::*;

impl AppView {
    pub(super) fn save_settings_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.set_host_input.read(cx).value().trim().to_string();
        let host = if host.is_empty() {
            "127.0.0.1".to_string()
        } else {
            host
        };
        let Ok(port) = self.set_port_input.read(cx).value().trim().parse::<u16>() else {
            push_toast(window, "OpenRGB port must be 1–65535.", true, cx);
            return;
        };
        if port == 0 {
            push_toast(window, "OpenRGB port must be 1–65535.", true, cx);
            return;
        }
        let Ok(brightness) = self
            .set_wp_bright_input
            .read(cx)
            .value()
            .trim()
            .parse::<u8>()
        else {
            push_toast(window, "Wallpaper brightness must be 1–100%.", true, cx);
            return;
        };
        let Ok(flow_speed_ms) = self
            .set_flow_speed_input
            .read(cx)
            .value()
            .trim()
            .parse::<u32>()
        else {
            push_toast(window, "Flow speed must be 500–30000 ms.", true, cx);
            return;
        };
        let Ok(flow_fps) = self
            .set_flow_fps_input
            .read(cx)
            .value()
            .trim()
            .parse::<u8>()
        else {
            push_toast(window, "Flow FPS must be 1–60.", true, cx);
            return;
        };
        let Ok(process_poll_ms) = self
            .set_proc_poll_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
        else {
            push_toast(
                window,
                "Process poll interval must be 250–10000 ms.",
                true,
                cx,
            );
            return;
        };
        let Ok(wallpaper_poll_ms) = self
            .set_wp_poll_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
        else {
            push_toast(
                window,
                "Wallpaper poll interval must be 500–30000 ms.",
                true,
                cx,
            );
            return;
        };

        let mut next = self.store.read(cx).settings.clone();
        next.openrgb_host = host;
        next.openrgb_port = port;
        next.wallpaper_mode = self.quick_wallpaper_mode;
        next.wallpaper_brightness = brightness.clamp(1, 100);
        next.flow_speed_ms = flow_speed_ms.clamp(500, 30_000);
        next.flow_fps = flow_fps.clamp(1, 60);
        next.process_poll_ms = process_poll_ms.clamp(250, 10_000);
        next.wallpaper_poll_ms = wallpaper_poll_ms.clamp(500, 30_000);

        save_settings_async(self.store.clone(), next, cx);
        refresh_hardware_async(self.store.clone(), Some(window.window_handle()), false, cx);
        push_toast(window, "Settings saved", false, cx);
    }

    pub(super) fn reset_settings_defaults(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let def = AppSettings::default();
        self.quick_wallpaper_mode = def.wallpaper_mode;
        self.set_host_input
            .update(cx, |i, cx| i.set_value(def.openrgb_host.clone(), window, cx));
        self.set_port_input.update(cx, |i, cx| {
            i.set_value(def.openrgb_port.to_string(), window, cx)
        });
        self.set_wp_bright_input.update(cx, |i, cx| {
            i.set_value(def.wallpaper_brightness.to_string(), window, cx)
        });
        self.set_flow_speed_input.update(cx, |i, cx| {
            i.set_value(def.flow_speed_ms.to_string(), window, cx)
        });
        self.set_flow_fps_input
            .update(cx, |i, cx| i.set_value(def.flow_fps.to_string(), window, cx));
        self.set_proc_poll_input.update(cx, |i, cx| {
            i.set_value(def.process_poll_ms.to_string(), window, cx)
        });
        self.set_wp_poll_input.update(cx, |i, cx| {
            i.set_value(def.wallpaper_poll_ms.to_string(), window, cx)
        });
        let (sys_dark, sys_accent) = {
            let store = self.store.read(cx);
            (store.system_dark, store.system_accent)
        };
        sync_theme(&def, sys_dark, sys_accent, Some(window), cx);
        save_settings_async(self.store.clone(), def, cx);
        push_toast(window, "Settings reset to defaults", false, cx);
    }

    pub(super) fn render_settings_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let (theme_mode, use_system_accent, sys_dark, sys_accent) = {
            let store = self.store.read(cx);
            (
                store.settings.effective_theme_mode(),
                store.settings.use_system_accent,
                store.system_dark,
                store.system_accent,
            )
        };
        let theme_tab_idx = match theme_mode {
            ThemePreference::System => 0,
            ThemePreference::Dark => 1,
            ThemePreference::Light => 2,
        };
        let sys_theme_note = match sys_dark {
            Some(true) => "Follow desktop theme (currently Dark)",
            Some(false) => "Follow desktop theme (currently Light)",
            None => "Follow desktop theme, or choose Dark / Light",
        };
        let wp_mode_idx = match self.quick_wallpaper_mode {
            WallpaperColorMode::Vibrant => 0,
            WallpaperColorMode::Dominant => 1,
            WallpaperColorMode::Palette => 2,
            WallpaperColorMode::Flow => 3,
        };

        let card = || {
            v_flex()
                .rounded(px(12.))
                .bg(p.surface)
                .border_1()
                .border_color(p.border)
                .overflow_hidden()
        };

        v_flex()
            .id("settings-tab-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .px_7()
            .py_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(680.))
                    .gap_6()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_end()
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .text_size(px(24.))
                                            .font_bold()
                                            .text_color(p.text)
                                            .child("Settings"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(p.text_muted)
                                            .child("~/.config/openrgb-ruler/settings.json"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("settings-reset-btn")
                                            .ghost()
                                            .h(px(34.))
                                            .px_3p5()
                                            .label("Reset")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reset_settings_defaults(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("settings-save-btn")
                                            .primary()
                                            .outline()
                                            .h(px(34.))
                                            .px_4()
                                            .icon(IconName::Check)
                                            .label("Save")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_settings_form(window, cx);
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(micro_label("General", p.text_dim))
                            .child(
                                card()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_medium()
                                                            .text_color(p.text)
                                                            .child("Start on login"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Launch minimized in the system tray"),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("autostart-switch")
                                                    .small()
                                                    .checked(self.autostart_enabled)
                                                    .on_change(cx.listener(
                                                        |this, checked: &bool, window, cx| {
                                                            this.toggle_autostart(
                                                                *checked, window, cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(Separator::horizontal())
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_medium()
                                                            .text_color(p.text)
                                                            .child("Appearance"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child(sys_theme_note),
                                                    ),
                                            )
                                            .child(
                                                segmented_tabs(
                                                    "settings-theme-tabs",
                                                    ["System", "Dark", "Light"],
                                                    theme_tab_idx,
                                                    p,
                                                    {
                                                        let this = cx.entity().clone();
                                                        move |ix, window, cx| {
                                                            let mode = match ix {
                                                                0 => ThemePreference::System,
                                                                1 => ThemePreference::Dark,
                                                                _ => ThemePreference::Light,
                                                            };
                                                            this.update(cx, |this, cx| {
                                                                let (mut s, sys_dark, sys_accent) = {
                                                                    let store = this.store.read(cx);
                                                                    (
                                                                        store.settings.clone(),
                                                                        store.system_dark,
                                                                        store.system_accent,
                                                                    )
                                                                };
                                                                s.theme_mode = Some(mode);
                                                                s.dark_mode = mode.resolve_dark(
                                                                    sys_dark,
                                                                    s.dark_mode,
                                                                );
                                                                sync_theme(
                                                                    &s,
                                                                    sys_dark,
                                                                    sys_accent,
                                                                    Some(window),
                                                                    cx,
                                                                );
                                                                save_settings_async(
                                                                    this.store.clone(),
                                                                    s,
                                                                    cx,
                                                                );
                                                            });
                                                        }
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(Separator::horizontal())
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_medium()
                                                            .text_color(p.text)
                                                            .child("System accent color"),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .gap_1p5()
                                                            .when_some(
                                                                sys_accent,
                                                                |el, rgb| {
                                                                    el.child(
                                                                        div()
                                                                            .size(px(10.))
                                                                            .rounded(px(999.))
                                                                            .bg(accent_to_hsla(rgb))
                                                                            .border_1()
                                                                            .border_color(
                                                                                p.border_strong,
                                                                            ),
                                                                    )
                                                                },
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(p.text_muted)
                                                                    .child(match sys_accent {
                                                                        Some(rgb) => format!(
                                                                            "Use desktop accent ({})",
                                                                            accent_to_hex(rgb)
                                                                        ),
                                                                        None => "Not reported by your desktop portal (uses default orange)".to_string(),
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("settings-system-accent-switch")
                                                    .small()
                                                    .checked(use_system_accent)
                                                    .on_change(cx.listener(
                                                        |this, checked: &bool, window, cx| {
                                                            let (mut s, sys_dark, sys_accent) = {
                                                                let store = this.store.read(cx);
                                                                (
                                                                    store.settings.clone(),
                                                                    store.system_dark,
                                                                    store.system_accent,
                                                                )
                                                            };
                                                            s.use_system_accent = *checked;
                                                            sync_theme(
                                                                &s,
                                                                sys_dark,
                                                                sys_accent,
                                                                Some(window),
                                                                cx,
                                                            );
                                                            save_settings_async(
                                                                this.store.clone(),
                                                                s,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
                                    .child(Separator::horizontal())
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                v_flex()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .text_size(px(13.))
                                                            .font_medium()
                                                            .text_color(p.text)
                                                            .child("Desktop notifications"),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Notify via D-Bus when rules fire or fail"),
                                                    ),
                                            )
                                            .child(
                                                Switch::new("notifications-switch")
                                                    .small()
                                                    .checked(
                                                        self.store
                                                            .read(cx)
                                                            .settings
                                                            .desktop_notifications,
                                                    )
                                                    .on_change(cx.listener(
                                                        |this, checked: &bool, window, cx| {
                                                            let mut s = this
                                                                .store
                                                                .read(cx)
                                                                .settings
                                                                .clone();
                                                            s.desktop_notifications = *checked;
                                                            save_settings_async(
                                                                this.store.clone(),
                                                                s,
                                                                cx,
                                                            );
                                                            push_toast(
                                                                window,
                                                                if *checked {
                                                                    "Desktop notifications enabled"
                                                                } else {
                                                                    "Desktop notifications disabled"
                                                                },
                                                                false,
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(micro_label("OpenRGB Server", p.text_dim))
                            .child(
                                card().child(
                                    v_flex()
                                        .gap_2p5()
                                        .p_4()
                                        .child(
                                            h_flex()
                                                .gap_3()
                                                .items_center()
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.text_muted)
                                                                .child("Host"),
                                                        )
                                                        .child(
                                                            Input::new(&self.set_host_input)
                                                                .small(),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .w(px(120.))
                                                        .gap_1()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .text_color(p.text_muted)
                                                                .child("Port"),
                                                        )
                                                        .child(
                                                            Input::new(&self.set_port_input)
                                                                .small(),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(p.text_dim)
                                                .child("Overridden by OPENRGB_HOST and OPENRGB_PORT when set."),
                                        ),
                                ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(micro_label("Wallpaper Sync", p.text_dim))
                            .child(
                                card()
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .gap_3()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .text_color(p.text)
                                                    .child("Default mode"),
                                            )
                                            .child(
                                                segmented_tabs(
                                                    "settings-wp-mode",
                                                    ["Vibrant", "Dominant", "Palette", "Flow"],
                                                    wp_mode_idx,
                                                    p,
                                                    {
                                                        let this = cx.entity().clone();
                                                        move |ix, _, cx| {
                                                            this.update(cx, |this, cx| {
                                                                this.quick_wallpaper_mode =
                                                                    match ix {
                                                                        1 => WallpaperColorMode::Dominant,
                                                                        2 => WallpaperColorMode::Palette,
                                                                        3 => WallpaperColorMode::Flow,
                                                                        _ => WallpaperColorMode::Vibrant,
                                                                    };
                                                                let mut s = this
                                                                    .store
                                                                    .read(cx)
                                                                    .settings
                                                                    .clone();
                                                                s.wallpaper_mode =
                                                                    this.quick_wallpaper_mode;
                                                                save_settings_async(
                                                                    this.store.clone(),
                                                                    s,
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            });
                                                        }
                                                    },
                                                ),
                                            ),
                                    )
                                    .child(Separator::horizontal())
                                    .child(
                                        h_flex()
                                            .justify_between()
                                            .items_center()
                                            .px_4()
                                            .py_3p5()
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_medium()
                                                    .text_color(p.text)
                                                    .child("Brightness (%)"),
                                            )
                                            .child(
                                                div().w(px(96.)).child(
                                                    Input::new(&self.set_wp_bright_input).small(),
                                                ),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        Collapsible::new()
                            .open(self.settings_advanced_open)
                            .child(
                                h_flex()
                                    .id("settings-advanced-toggle")
                                    .cursor_pointer()
                                    .gap_1p5()
                                    .items_center()
                                    .py_1()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.settings_advanced_open = !this.settings_advanced_open;
                                        cx.notify();
                                    }))
                                    .child(
                                        Icon::new(if self.settings_advanced_open {
                                            IconName::ChevronDown
                                        } else {
                                            IconName::ChevronRight
                                        })
                                        .size(px(12.))
                                        .text_color(p.text_dim),
                                    )
                                    .child(micro_label("Advanced Timing", p.text_dim)),
                            )
                            .content(
                                div().pt_2().child(
                                    card().child(
                                        h_flex()
                                            .gap_3()
                                            .flex_wrap()
                                            .p_4()
                                            .child(
                                                v_flex()
                                                    .w(px(136.))
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Flow ms / color"),
                                                    )
                                                    .child(
                                                        Input::new(&self.set_flow_speed_input)
                                                            .small(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .w(px(110.))
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Flow FPS"),
                                                    )
                                                    .child(
                                                        Input::new(&self.set_flow_fps_input)
                                                            .small(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .w(px(140.))
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Process scan (ms)"),
                                                    )
                                                    .child(
                                                        Input::new(&self.set_proc_poll_input)
                                                            .small(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .w(px(150.))
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(p.text_muted)
                                                            .child("Wallpaper check (ms)"),
                                                    )
                                                    .child(
                                                        Input::new(&self.set_wp_poll_input).small(),
                                                    ),
                                            ),
                                    ),
                                ),
                            ),
                    ),
            )
    }
}
