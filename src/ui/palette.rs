use gpui_kit::{
    App, Global, Hsla, IntoElement, InteractiveElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window,
    assets::IconName,
    component::{ActiveTheme as _, StyledExt as _, Theme, ThemeMode, h_flex},
    div, hsla, px, rgb,
};

use crate::config::AppSettings;
use crate::ui::state::hex_to_hsla;
use crate::wallpaper::WallpaperPalette;

#[derive(Clone, Copy)]
struct ActivePalette(UiPalette);

impl Global for ActivePalette {}

/// Bespoke surface, border, text, and accent tokens inspired by Irori, Kopuz, Navop, and Argus.
#[derive(Clone, Copy)]
pub struct UiPalette {
    pub is_dark: bool,
    pub sidebar_bg: Hsla,
    pub canvas_bg: Hsla,
    pub surface: Hsla,
    pub surface_hover: Hsla,
    pub surface_subtle: Hsla,
    pub status_bar_bg: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_dim: Hsla,
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub accent_soft: Hsla,
    pub accent_fg: Hsla,
    pub success: Hsla,
    pub danger: Hsla,
}

impl UiPalette {
    pub fn for_mode(is_dark: bool) -> Self {
        Self::for_theme(is_dark, None)
    }

    pub fn for_theme(is_dark: bool, custom_accent: Option<(f64, f64, f64)>) -> Self {
        let mut p = if is_dark {
            // Irori obsidian canvas + warm hearth-orange accent
            let accent: Hsla = rgb(0xf97316).into();
            Self {
                is_dark: true,
                sidebar_bg: rgb(0x0e0f12).into(),
                canvas_bg: rgb(0x131418).into(),
                surface: rgb(0x1a1c22).into(),
                surface_hover: rgb(0x21242c).into(),
                surface_subtle: rgb(0x16181d).into(),
                status_bar_bg: rgb(0x0c0d10).into(),
                border: hsla(0.0, 0.0, 1.0, 0.075),
                border_strong: hsla(0.0, 0.0, 1.0, 0.145),
                text: rgb(0xf3f4f6).into(),
                text_muted: rgb(0x8e939e).into(),
                text_dim: rgb(0x5c616c).into(),
                accent,
                accent_hover: rgb(0xfb923c).into(),
                accent_soft: accent.opacity(0.14),
                accent_fg: rgb(0xffffff).into(),
                success: rgb(0x22c55e).into(),
                danger: rgb(0xef4444).into(),
            }
        } else {
            // Navop / Argus crisp cool-gray canvas + pure white elevated cards
            let accent: Hsla = rgb(0xea580c).into();
            Self {
                is_dark: false,
                sidebar_bg: rgb(0xf2f4f7).into(),
                canvas_bg: rgb(0xf7f8fa).into(),
                surface: rgb(0xffffff).into(),
                surface_hover: rgb(0xf9fafb).into(),
                surface_subtle: rgb(0xedeff3).into(),
                status_bar_bg: rgb(0xf0f2f5).into(),
                border: rgb(0xe4e7ec).into(),
                border_strong: rgb(0xd0d5dd).into(),
                text: rgb(0x101828).into(),
                text_muted: rgb(0x667085).into(),
                text_dim: rgb(0x98a2b3).into(),
                accent,
                accent_hover: rgb(0xc2410c).into(),
                accent_soft: accent.opacity(0.11),
                accent_fg: rgb(0xffffff).into(),
                success: rgb(0x16a34a).into(),
                danger: rgb(0xdc2626).into(),
            }
        };

        if let Some((r, g, b)) = custom_accent {
            let accent = accent_to_hsla((r, g, b));
            let hover_l = if is_dark {
                (accent.l + 0.08).min(0.88)
            } else {
                (accent.l - 0.08).max(0.15)
            };
            let luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            p.accent = accent;
            p.accent_hover = hsla(accent.h, accent.s, hover_l, accent.a);
            p.accent_soft = accent.opacity(if is_dark { 0.14 } else { 0.11 });
            p.accent_fg = if luminance > 0.62 {
                rgb(0x101828).into()
            } else {
                rgb(0xffffff).into()
            };
        }

        p
    }
}

/// Convert a portal `accent-color` `(r, g, b)` tuple (`0.0..=1.0`) to GPUI `Hsla`.
pub fn accent_to_hsla((r, g, b): (f64, f64, f64)) -> Hsla {
    let rgba = gpui_kit::Rgba {
        r: r.clamp(0.0, 1.0) as f32,
        g: g.clamp(0.0, 1.0) as f32,
        b: b.clamp(0.0, 1.0) as f32,
        a: 1.0,
    };
    rgba.into()
}

/// Format a portal `accent-color` `(r, g, b)` tuple (`0.0..=1.0`) as `#RRGGBB`.
pub fn accent_to_hex((r, g, b): (f64, f64, f64)) -> String {
    let to_u8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", to_u8(r), to_u8(g), to_u8(b))
}

/// Return the currently active `UiPalette` (including dynamic system accent if enabled).
pub fn active_palette(cx: &App) -> UiPalette {
    cx.try_global::<ActivePalette>()
        .map(|g| g.0)
        .unwrap_or_else(|| UiPalette::for_mode(cx.theme().is_dark()))
}

/// Resolve and apply theme mode + optional system accent from `AppSettings`.
pub fn sync_theme(
    settings: &AppSettings,
    system_dark: Option<bool>,
    system_accent: Option<(f64, f64, f64)>,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let dark = settings
        .effective_theme_mode()
        .resolve_dark(system_dark, settings.dark_mode);
    let accent = if settings.use_system_accent {
        system_accent
    } else {
        None
    };
    apply_theme_with_accent(dark, accent, window, cx);
}

/// Apply our dark/light mode and tune GPUI Kit's global theme colors to match `UiPalette`.
pub fn apply_theme_with_accent(
    dark: bool,
    custom_accent: Option<(f64, f64, f64)>,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);

    let p = UiPalette::for_theme(dark, custom_accent);
    cx.set_global(ActivePalette(p));
    Theme::update(cx, |theme| {
        // Surface & chrome tokens
        theme.colors.background = p.canvas_bg;
        theme.colors.foreground = p.text;
        theme.colors.sidebar = p.sidebar_bg;
        theme.colors.sidebar_border = p.border;
        theme.colors.sidebar_accent = p.surface_hover;
        theme.colors.sidebar_accent_foreground = p.text;
        theme.colors.title_bar = p.sidebar_bg;
        theme.colors.title_bar_border = p.border;
        theme.colors.status_bar = p.status_bar_bg;
        theme.colors.status_bar_border = p.border;
        theme.colors.border = p.border;
        theme.colors.input = p.border;
        theme.colors.ring = p.accent;
        theme.colors.popover = p.surface;
        theme.colors.popover_foreground = p.text;
        theme.colors.muted = p.surface_subtle;
        theme.colors.muted_foreground = p.text_muted;
        theme.colors.accent = p.surface_hover;
        theme.colors.accent_foreground = p.text;

        // Primary & semantic accent tokens
        theme.colors.primary = p.accent;
        theme.colors.primary_hover = p.accent_hover;
        theme.colors.primary_active = p.accent_hover;
        theme.colors.primary_foreground = p.accent_fg;

        theme.colors.secondary = p.surface_subtle;
        theme.colors.secondary_hover = p.surface_hover;
        theme.colors.secondary_active = p.surface;
        theme.colors.secondary_foreground = p.text_muted;

        theme.colors.danger = p.danger;
        theme.colors.danger_hover = p.danger.opacity(0.9);
        theme.colors.danger_active = p.danger.opacity(0.8);
        theme.colors.danger_foreground = p.accent_fg;

        theme.colors.success = p.success;
        theme.colors.success_hover = p.success.opacity(0.9);
        theme.colors.success_active = p.success.opacity(0.8);
        theme.colors.success_foreground = p.accent_fg;

        // Unified Button tokens — soft translucent accent + calm subtle neutral surfaces
        theme.colors.button = p.surface_subtle;
        theme.colors.button_hover = p.surface_hover;
        theme.colors.button_active = if dark {
            rgb(0x282c36).into()
        } else {
            rgb(0xe4e7ec).into()
        };
        theme.colors.button_foreground = p.text;

        theme.colors.button_primary = p.accent.opacity(if dark { 0.14 } else { 0.11 });
        theme.colors.button_primary_hover = p.accent.opacity(if dark { 0.24 } else { 0.18 });
        theme.colors.button_primary_active = p.accent.opacity(if dark { 0.34 } else { 0.26 });
        theme.colors.button_primary_foreground = if dark { p.text } else { p.accent };

        theme.colors.button_secondary = p.surface_subtle;
        theme.colors.button_secondary_hover = p.surface_hover;
        theme.colors.button_secondary_active = p.surface;
        theme.colors.button_secondary_foreground = p.text_muted;

        theme.colors.button_danger = p.danger.opacity(0.14);
        theme.colors.button_danger_hover = p.danger.opacity(0.24);
        theme.colors.button_danger_active = p.danger.opacity(0.34);
        theme.colors.button_danger_foreground = p.danger;

        theme.colors.button_success = p.success.opacity(0.14);
        theme.colors.button_success_hover = p.success.opacity(0.24);
        theme.colors.button_success_active = p.success.opacity(0.34);
        theme.colors.button_success_foreground = p.success;

        // Unified Tab & Segmented TabBar tokens
        theme.colors.tab_bar = p.sidebar_bg;
        theme.colors.tab_bar_segmented = p.surface_subtle;
        theme.colors.tab = gpui_kit::transparent_black();
        theme.colors.tab_foreground = p.text_muted;
        theme.colors.tab_active = p.accent_soft;
        theme.colors.tab_active_foreground = p.text;

        // Controls
        theme.colors.switch = p.surface_hover;

        // Harmonized corner radii matching our 12px cards & 9px controls
        theme.radius = px(9.);
        theme.radius_lg = px(12.);
    });
}

/// Subtle Kopuz-style ambient wash color derived from the active wallpaper (falls back to accent).
pub fn ambient_color(wp: Option<&WallpaperPalette>, fallback: Hsla) -> Hsla {
    wp.map(|p| hex_to_hsla(&p.vibrant)).unwrap_or(fallback)
}

/// Pick a fitting Lucide icon for an OpenRGB device based on its controller name.
pub fn device_icon(name: &str) -> IconName {
    let lower = name.to_lowercase();
    if lower.contains("geforce")
        || lower.contains("radeon")
        || lower.contains("rtx")
        || lower.contains("rx ")
        || lower.contains("gtx")
        || lower.contains("gpu")
    {
        IconName::Gpu
    } else if lower.contains("ddr")
        || lower.contains("ram")
        || lower.contains("dimm")
        || lower.contains("vengeance")
        || lower.contains("trident")
        || lower.contains("dominator")
        || lower.contains("fury")
        || lower.contains("ballistix")
    {
        IconName::MemoryStick
    } else if lower.contains("keyboard") || lower.contains("keychron") || lower.contains("wooting") {
        IconName::Keyboard
    } else if lower.contains("mouse") || lower.contains("deathadder") || lower.contains("g502") {
        IconName::Mouse
    } else if lower.contains("headset") || lower.contains("headphone") || lower.contains("arctis") {
        IconName::Headphones
    } else if lower.contains("monitor") || lower.contains("display") || lower.contains("screen") {
        IconName::Monitor
    } else if lower.contains("fan")
        || lower.contains("cooler")
        || lower.contains("kraken")
        || lower.contains("commander")
        || lower.contains("aio")
    {
        IconName::Fan
    } else if lower.contains("controller")
        || lower.contains("gamepad")
        || lower.contains("dualsense")
    {
        IconName::Gamepad2
    } else if lower.contains("msi")
        || lower.contains("asus")
        || lower.contains("rog")
        || lower.contains("gigabyte")
        || lower.contains("aorus")
        || lower.contains("asrock")
        || lower.contains("pro z")
        || lower.contains("b650")
        || lower.contains("b550")
        || lower.contains("z790")
        || lower.contains("x670")
        || lower.contains("motherboard")
        || lower.contains("mainboard")
    {
        IconName::Cpu
    } else {
        IconName::Lightbulb
    }
}

/// Crisp uppercase micro-label used above sections and inside KPI cards.
pub fn micro_label(text: impl Into<String>, color: Hsla) -> impl IntoElement {
    div()
        .text_size(px(11.))
        .font_semibold()
        .text_color(color)
        .child(text.into().to_uppercase())
}

/// Cohesive segmented tab control styled to match the soft-accent bordered chip design.
pub fn segmented_tabs<const N: usize>(
    id: &'static str,
    labels: [&'static str; N],
    selected: usize,
    p: UiPalette,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_select = std::rc::Rc::new(on_select);
    h_flex()
        .id(id)
        .items_center()
        .gap(px(2.))
        .p(px(3.))
        .rounded(px(10.))
        .bg(p.surface_subtle)
        .border_1()
        .border_color(p.border)
        .children(labels.into_iter().enumerate().map(|(ix, label)| {
            let active = ix == selected;
            let cb = on_select.clone();
            div()
                .id((id, ix))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .h(px(30.))
                .px_3p5()
                .rounded(px(7.))
                .text_xs()
                .font_medium()
                .bg(if active {
                    p.accent_soft
                } else {
                    gpui_kit::transparent_black()
                })
                .border_1()
                .border_color(if active {
                    p.accent.opacity(0.6)
                } else {
                    gpui_kit::transparent_black()
                })
                .text_color(if active { p.text } else { p.text_muted })
                .hover(move |s| {
                    if active {
                        s.border_color(p.accent).bg(p.accent.opacity(0.2))
                    } else {
                        s.text_color(p.text).bg(p.surface_hover)
                    }
                })
                .on_click(move |_, window, cx| cb(ix, window, cx))
                .child(label)
        }))
}
