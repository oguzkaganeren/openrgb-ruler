use gpui_kit::{
    App, Hsla, IntoElement, ParentElement as _, Styled as _, Window,
    assets::IconName,
    component::{StyledExt as _, Theme, ThemeMode},
    div, hsla, px, rgb,
};

use crate::ui::state::hex_to_hsla;
use crate::wallpaper::WallpaperPalette;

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
        if is_dark {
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
        }
    }
}

/// Apply our dark/light mode and tune GPUI Kit's global theme colors to match `UiPalette`.
pub fn apply_theme(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, window, cx);

    let p = UiPalette::for_mode(dark);
    Theme::update(cx, |theme| {
        theme.colors.background = p.canvas_bg;
        theme.colors.foreground = p.text;
        theme.colors.sidebar = p.sidebar_bg;
        theme.colors.sidebar_border = p.border;
        theme.colors.sidebar_accent = p.surface_hover;
        theme.colors.title_bar = p.sidebar_bg;
        theme.colors.border = p.border;
        theme.colors.input = p.border_strong;
        theme.colors.ring = p.accent;
        theme.colors.primary = p.accent;
        theme.colors.primary_hover = p.accent_hover;
        theme.colors.primary_active = p.accent_hover;
        theme.colors.primary_foreground = p.accent_fg;
        theme.colors.button_primary = p.accent;
        theme.colors.button_primary_hover = p.accent_hover;
        theme.colors.button_primary_active = p.accent_hover;
        theme.colors.button_primary_foreground = p.accent_fg;
        theme.colors.switch = p.surface_hover;
        theme.colors.secondary = p.surface_subtle;
        theme.colors.muted = p.surface_subtle;
        theme.colors.muted_foreground = p.text_muted;
        theme.colors.popover = p.surface;
        theme.colors.accent = p.surface_hover;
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
