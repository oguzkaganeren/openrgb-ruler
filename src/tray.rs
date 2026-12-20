use ksni::menu::{StandardItem, SubMenu};
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;

fn escape_menu_label(label: &str) -> String {
    label.replace('_', "__")
}

const ICON_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
const ICON_64_PNG: &[u8] = include_bytes!("../icons/64x64.png");

fn decode_argb32_icon(png_bytes: &[u8]) -> Option<ksni::Icon> {
    let rgba = image::load_from_memory(png_bytes).ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    let mut data = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        // StatusNotifierItem expects ARGB32 in network (big-endian) byte order.
        data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    Some(ksni::Icon {
        width: width as i32,
        height: height as i32,
        data,
    })
}

fn embedded_tray_icons() -> Vec<ksni::Icon> {
    static ICONS: OnceLock<Vec<ksni::Icon>> = OnceLock::new();
    ICONS
        .get_or_init(|| {
            [ICON_32_PNG, ICON_64_PNG]
                .into_iter()
                .filter_map(decode_argb32_icon)
                .collect()
        })
        .clone()
}

#[derive(Debug, Clone)]
pub enum TrayCmd {
    Show,
    Hide,
    EnableAll,
    DisableAll,
    SyncWallpaper,
    TurnOffAll,
    RunRule(String),
    ActivateGroup(String),
    LoadProfile(String),
    SetColor { hex: String, percent: u8 },
    Pause(u64),
    ToggleRule(String),
    Quit,
}

pub struct AppTray {
    sender: UnboundedSender<TrayCmd>,
    pub window_visible: bool,
    pub active_rules: usize,
    pub total_rules: usize,
    pub profiles: Vec<String>,
    pub groups: Vec<String>,
    pub wallpaper_mode_label: String,
}

impl AppTray {
    pub fn new(sender: UnboundedSender<TrayCmd>, window_visible: bool) -> Self {
        Self {
            sender,
            window_visible,
            active_rules: 0,
            total_rules: 0,
            profiles: Vec::new(),
            groups: Vec::new(),
            wallpaper_mode_label: "Vibrant".to_string(),
        }
    }
}

impl ksni::Tray for AppTray {
    fn id(&self) -> String {
        "openrgb-ruler".to_string()
    }

    fn icon_name(&self) -> String {
        "openrgb-ruler".to_string()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        embedded_tray_icons()
    }

    fn title(&self) -> String {
        "OpenRGB Ruler".to_string()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let cmd = if self.window_visible {
            TrayCmd::Hide
        } else {
            TrayCmd::Show
        };
        let _ = self.sender.send(cmd);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        let toggle_label = if self.window_visible {
            "Hide Window"
        } else {
            "Show Window"
        };
        let mut items: Vec<ksni::MenuItem<Self>> = vec![
            StandardItem {
                label: toggle_label.into(),
                activate: Box::new(|t: &mut Self| {
                    let cmd = if t.window_visible {
                        TrayCmd::Hide
                    } else {
                        TrayCmd::Show
                    };
                    let _ = t.sender.send(cmd);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: format!("Rules: {} / {} active", self.active_rules, self.total_rules),
                enabled: false,
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Enable All Rules".into(),
                enabled: self.active_rules < self.total_rules,
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::EnableAll);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Disable All Rules".into(),
                enabled: self.active_rules > 0,
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::DisableAll);
                }),
                ..Default::default()
            }
            .into(),
        ];

        if !self.groups.is_empty() {
            let submenu = self
                .groups
                .iter()
                .map(|grp| {
                    let name = grp.clone();
                    StandardItem {
                        label: escape_menu_label(grp),
                        activate: Box::new(move |t: &mut Self| {
                            let _ = t.sender.send(TrayCmd::ActivateGroup(name.clone()));
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect();
            items.push(
                SubMenu {
                    label: "Switch Group".into(),
                    submenu,
                    ..Default::default()
                }
                .into(),
            );
        }

        if !self.profiles.is_empty() {
            let submenu = self
                .profiles
                .iter()
                .map(|prof| {
                    let name = prof.clone();
                    StandardItem {
                        label: escape_menu_label(prof),
                        activate: Box::new(move |t: &mut Self| {
                            let _ = t.sender.send(TrayCmd::LoadProfile(name.clone()));
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect();
            items.push(
                SubMenu {
                    label: "Load Profile".into(),
                    submenu,
                    ..Default::default()
                }
                .into(),
            );
        }

        items.extend([
            SubMenu {
                label: "Snooze Automation".into(),
                submenu: vec![
                    StandardItem {
                        label: "Pause 15 Minutes".into(),
                        activate: Box::new(|t: &mut Self| {
                            let _ = t.sender.send(TrayCmd::Pause(15 * 60));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    StandardItem {
                        label: "Pause 1 Hour".into(),
                        activate: Box::new(|t: &mut Self| {
                            let _ = t.sender.send(TrayCmd::Pause(60 * 60));
                        }),
                        ..Default::default()
                    }
                    .into(),
                    StandardItem {
                        label: "Resume Automation".into(),
                        activate: Box::new(|t: &mut Self| {
                            let _ = t.sender.send(TrayCmd::Pause(0));
                        }),
                        ..Default::default()
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: format!("Sync to Wallpaper ({})", self.wallpaper_mode_label),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::SyncWallpaper);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Turn Off All LEDs".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::TurnOffAll);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]);

        items
    }
}
