use ksni::menu::StandardItem;
use std::sync::OnceLock;
use tokio::sync::mpsc::UnboundedSender;

const ICON_32_PNG: &[u8] = include_bytes!("../icons/32x32.png");
const ICON_64_PNG: &[u8] = include_bytes!("../icons/64x64.png");

fn decode_argb32_icon(png_bytes: &[u8]) -> Option<ksni::Icon> {
    let rgba = image::load_from_memory(png_bytes).ok()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    let raw = rgba.into_raw();
    let mut data = Vec::with_capacity(raw.len());
    for px in raw.chunks_exact(4) {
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
    LoadProfile(String),
    SetColor { hex: String, percent: u8 },
    Quit,
}

pub struct AppTray {
    sender: UnboundedSender<TrayCmd>,
}

impl AppTray {
    pub fn new(sender: UnboundedSender<TrayCmd>) -> Self {
        Self { sender }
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
        let _ = self.sender.send(TrayCmd::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            StandardItem {
                label: "Show Window".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::Show);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Hide Window".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::Hide);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Enable All Rules".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::EnableAll);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Disable All Rules".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.sender.send(TrayCmd::DisableAll);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Sync LEDs to Wallpaper".into(),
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
        ]
    }
}
