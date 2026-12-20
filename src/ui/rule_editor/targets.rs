use super::*;

impl RuleEditorView {
    pub(super) fn render_devices_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let store_snap = self.store.read(cx);
        let devices = store_snap.devices.clone();
        let refreshing = store_snap.hardware_refreshing;

        v_flex()
            .gap_3p5()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(micro_label("Target Devices", p.text_dim))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .when(self.specific_devices, |this| {
                                this.child(
                                    Button::new("ed-refresh-devs")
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
                                )
                            })
                            .child(
                                segmented_tabs(
                                    "editor-device-tabs",
                                    ["All Devices", "Specific Devices & Zones"],
                                    if self.specific_devices { 1 } else { 0 },
                                    p,
                                    {
                                        let this = cx.entity().clone();
                                        move |ix, _, cx| {
                                            this.update(cx, |this, cx| {
                                                this.specific_devices = ix == 1;
                                                cx.notify();
                                            });
                                        }
                                    },
                                ),
                            ),
                    ),
            )
            .when(!self.specific_devices, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(p.text_muted)
                        .child("Applies to every connected OpenRGB device and zone."),
                )
            })
            .when(self.specific_devices, |this| {
                this.child(
                    v_flex()
                        .gap_2()
                        .when(devices.is_empty(), |this| {
                            this.child(
                                div()
                                    .p_3()
                                    .rounded(px(9.))
                                    .bg(p.surface_subtle)
                                    .border_1()
                                    .border_color(p.border)
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child("No OpenRGB devices detected. Ensure OpenRGB has device permissions, then click Refresh."),
                            )
                        })
                        .children(devices.into_iter().map(|dev| {
                            let dev_id = dev.id;
                            let whole_checked = self.selected_device_ids.contains(&dev_id);
                            let has_multi_zones = dev.zones.len() > 1;
                            let any_zone_checked = !whole_checked
                                && self
                                    .selected_zone_targets
                                    .iter()
                                    .any(|(d, _)| *d == dev_id);
                            let active = whole_checked || any_zone_checked;
                            let all_zone_ids: Vec<u32> = dev.zones.iter().map(|z| z.id).collect();

                            v_flex()
                                .gap_2()
                                .px_3p5()
                                .py_2p5()
                                .rounded(px(10.))
                                .bg(if active {
                                    p.accent_soft
                                } else {
                                    p.surface_subtle
                                })
                                .border_1()
                                .border_color(if active {
                                    p.accent.opacity(0.6)
                                } else {
                                    p.border
                                })
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            Checkbox::new(("ed-dev-chk", dev_id as usize))
                                                .checked(whole_checked)
                                                .label(format!("#{}  {}", dev.id, dev.name))
                                                .on_change(cx.listener(
                                                    move |this, next: &bool, _, cx| {
                                                        if *next {
                                                            this.selected_device_ids.insert(dev_id);
                                                            this.selected_zone_targets
                                                                .retain(|(d, _)| *d != dev_id);
                                                        } else {
                                                            this.selected_device_ids
                                                                .remove(&dev_id);
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        )
                                        .when(has_multi_zones, |this| {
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
                                                    .text_color(p.text_muted)
                                                    .child(format!("{} zones", dev.zones.len())),
                                            )
                                        }),
                                )
                                .when(has_multi_zones, |this| {
                                    this.child(
                                        h_flex().pl_6().flex_wrap().gap_1p5().children(
                                            dev.zones.into_iter().map(|z| {
                                                let zid = z.id;
                                                let zt = (dev_id, zid);
                                                let z_checked = whole_checked
                                                    || self.selected_zone_targets.contains(&zt);
                                                let sibling_zones = all_zone_ids.clone();
                                                let btn = Button::new((
                                                    "ed-zone-pill",
                                                    (dev_id as usize) * 100 + zid as usize,
                                                ))
                                                .xsmall()
                                                .label(format!("Z{zid} · {}", z.name))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.selected_device_ids.contains(&dev_id) {
                                                        // Transition from whole-device to all zones except this one.
                                                        this.selected_device_ids.remove(&dev_id);
                                                        for other in &sibling_zones {
                                                            if *other != zid {
                                                                this.selected_zone_targets
                                                                    .insert((dev_id, *other));
                                                            }
                                                        }
                                                    } else if this
                                                        .selected_zone_targets
                                                        .contains(&zt)
                                                    {
                                                        this.selected_zone_targets.remove(&zt);
                                                    } else {
                                                        this.selected_zone_targets.insert(zt);
                                                    }
                                                    cx.notify();
                                                }));
                                                if z_checked {
                                                    btn.primary().outline()
                                                } else {
                                                    btn.outline()
                                                }
                                            }),
                                        ),
                                    )
                                })
                        })),
                )
            })
    }
}
