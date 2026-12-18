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
            push_toast(window, "Process poll interval must be 250–10000 ms.", true, cx);
            return;
        };
        let Ok(wallpaper_poll_ms) = self
            .set_wp_poll_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
        else {
            push_toast(window, "Wallpaper poll interval must be 500–30000 ms.", true, cx);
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
        self.set_port_input
            .update(cx, |i, cx| i.set_value(def.openrgb_port.to_string(), window, cx));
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
        Theme::change(ThemeMode::Dark, Some(window), cx);
        save_settings_async(self.store.clone(), def, cx);
        push_toast(window, "Settings reset to defaults", false, cx);
    }

    pub(super) fn render_settings_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let is_dark = theme.is_dark();
        let wp_mode_idx = match self.quick_wallpaper_mode {
            WallpaperColorMode::Vibrant => 0,
            WallpaperColorMode::Dominant => 1,
            WallpaperColorMode::Palette => 2,
            WallpaperColorMode::Flow => 3,
        };

        v_flex()
            .id("settings-tab-scroll")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_xl()
                                    .font_bold()
                                    .text_color(theme.foreground)
                                    .child("Settings"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Saved automatically to ~/.config/openrgb-ruler/settings.json"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("settings-reset-btn")
                                    .outline()
                                    .small()
                                    .label("Reset Defaults")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.reset_settings_defaults(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("settings-save-btn")
                                    .primary()
                                    .small()
                                    .icon(IconName::Check)
                                    .label("Save Settings")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_settings_form(window, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("APPEARANCE"),
                    )
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.foreground)
                                    .child("Color theme"),
                            )
                            .child(
                                TabBar::new("settings-theme-tabs")
                                    .segmented()
                                    .small()
                                    .selected_index(usize::from(!is_dark))
                                    .on_click(cx.listener(|this, ix: &usize, window, cx| {
                                        let dark = *ix == 0;
                                        Theme::change(
                                            if dark {
                                                ThemeMode::Dark
                                            } else {
                                                ThemeMode::Light
                                            },
                                            Some(window),
                                            cx,
                                        );
                                        let mut s = this.store.read(cx).settings.clone();
                                        s.dark_mode = dark;
                                        save_settings_async(this.store.clone(), s, cx);
                                    }))
                                    .child(Tab::new().label("Dark"))
                                    .child(Tab::new().label("Light")),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("OPENRGB SDK SERVER"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .items_center()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Host"))
                                    .child(Input::new(&self.set_host_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(120.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Port"))
                                    .child(Input::new(&self.set_port_input).small()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("OPENRGB_HOST and OPENRGB_PORT environment variables override these values when set."),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("WALLPAPER SYNC DEFAULTS (TRAY & QUICK SYNC)"),
                    )
                    .child(
                        TabBar::new("settings-wp-mode")
                            .segmented()
                            .small()
                            .selected_index(wp_mode_idx)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.quick_wallpaper_mode = match *ix {
                                    1 => WallpaperColorMode::Dominant,
                                    2 => WallpaperColorMode::Palette,
                                    3 => WallpaperColorMode::Flow,
                                    _ => WallpaperColorMode::Vibrant,
                                };
                                let mut s = this.store.read(cx).settings.clone();
                                s.wallpaper_mode = this.quick_wallpaper_mode;
                                save_settings_async(this.store.clone(), s, cx);
                                cx.notify();
                            }))
                            .child(Tab::new().label("Vibrant"))
                            .child(Tab::new().label("Dominant"))
                            .child(Tab::new().label("Palette"))
                            .child(Tab::new().label("Color Flow")),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .w(px(120.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Brightness (%)"))
                                    .child(Input::new(&self.set_wp_bright_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(130.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Flow ms / color"))
                                    .child(Input::new(&self.set_flow_speed_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(110.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Flow FPS"))
                                    .child(Input::new(&self.set_flow_fps_input).small()),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_3()
                    .p_4()
                    .rounded(theme.radius_tokens().lg)
                    .bg(theme.secondary.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .text_xs()
                            .font_semibold()
                            .text_color(theme.muted_foreground)
                            .child("WATCHER POLLING INTERVALS"),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .w(px(160.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Process scan (ms)"))
                                    .child(Input::new(&self.set_proc_poll_input).small()),
                            )
                            .child(
                                v_flex()
                                    .w(px(160.))
                                    .gap_1()
                                    .child(div().text_xs().text_color(theme.muted_foreground).child("Wallpaper check (ms)"))
                                    .child(Input::new(&self.set_wp_poll_input).small()),
                            ),
                    ),
            )
    }
}
