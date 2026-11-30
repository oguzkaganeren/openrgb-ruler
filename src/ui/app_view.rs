use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, Theme, ThemeMode,
        TitleBar, WindowExt as _,
        button::{Button, ButtonVariant, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant, EmptyTitle},
        h_flex,
        input::{Input, InputEvent, InputState},
        scroll::ScrollableElement as _,
        separator::Separator,
        sidebar::{
            Sidebar, SidebarCollapsible, SidebarFooter, SidebarGroup, SidebarHeader, SidebarMenu,
            SidebarMenuItem,
        },
        switch::Switch,
        tab::{Tab, TabBar},
        tag::Tag,
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};

use crate::app_state;
use crate::autostart;
use crate::model::{DeviceTarget, RgbAction, RgbDevice, Rule, Trigger};
use crate::ui::rule_editor::RuleEditorView;
use crate::ui::state::{
    AppStore, execute_action_async, hex_scaled_to_hsla, hex_to_hsla, push_toast,
    refresh_hardware_async,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Rules,
    Devices,
    Activity,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleFilter {
    All,
    Active,
    Paused,
}

impl RuleFilter {
    fn index(self) -> usize {
        match self {
            RuleFilter::All => 0,
            RuleFilter::Active => 1,
            RuleFilter::Paused => 2,
        }
    }

    fn from_index(ix: usize) -> Self {
        match ix {
            1 => RuleFilter::Active,
            2 => RuleFilter::Paused,
            _ => RuleFilter::All,
        }
    }
}

pub struct AppView {
    store: Entity<AppStore>,
    active_tab: ActiveTab,
    filter: RuleFilter,
    search_input: Entity<InputState>,
    search_query: String,
    autostart_enabled: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    pub fn new(store: Entity<AppStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search rules by name, trigger, or action...")
        });

        let mut subscriptions = Vec::new();
        subscriptions.push(cx.observe(&store, |_, _, cx| cx.notify()));
        subscriptions.push(cx.subscribe(
            &search_input,
            |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));

        Self {
            store,
            active_tab: ActiveTab::Rules,
            filter: RuleFilter::All,
            search_input,
            search_query: String::new(),
            autostart_enabled: autostart::get_autostart(),
            _subscriptions: subscriptions,
        }
    }

    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let openrgb_ok = self.store.read(cx).openrgb_available;
        let is_dark = cx.theme().is_dark();

        TitleBar::new().child(
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .pr_2()
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .size(px(16.))
                                .rounded_full()
                                .bg(linear_gradient(
                                    135.,
                                    linear_color_stop(rgb(0xef4444), 0.0),
                                    linear_color_stop(rgb(0x6366f1), 1.0),
                                )),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_semibold()
                                .text_color(cx.theme().foreground)
                                .child("OpenRGB Ruler"),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(if openrgb_ok {
                            Tag::success().outline().xsmall().child("OpenRGB Ready")
                        } else {
                            Tag::danger().outline().xsmall().child("OpenRGB Not Found")
                        })
                        .child(
                            Button::new("toggle-theme-btn")
                                .ghost()
                                .xsmall()
                                .icon(if is_dark {
                                    IconName::Sun
                                } else {
                                    IconName::Moon
                                })
                                .tooltip(if is_dark {
                                    "Switch to Light theme"
                                } else {
                                    "Switch to Dark theme"
                                })
                                .on_click(|_, window, cx| {
                                    let next = if cx.theme().is_dark() {
                                        ThemeMode::Light
                                    } else {
                                        ThemeMode::Dark
                                    };
                                    Theme::change(next, Some(window), cx);
                                }),
                        ),
                ),
        )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let rules = store_snap.all_rules();
        let total_rules = rules.len();
        let active_rules = rules.iter().filter(|r| r.enabled).count();
        let device_count = store_snap.devices.len();
        let activity_count = store_snap.activity.len();
        let openrgb_ok = store_snap.openrgb_available;
        let last_event = store_snap.last_event_summary.clone();

        Sidebar::new("app-sidebar")
            .w(px(248.))
            .collapsible(SidebarCollapsible::None)
            .border_r_1()
            .header(
                SidebarHeader::new().child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .pt_1()
                        .child(
                            v_flex()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_bold()
                                        .text_color(theme.foreground)
                                        .child("RGB Automation"),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("{active_rules} / {total_rules} rules active")),
                                ),
                        )
                        .child(
                            Button::new("sidebar-new-rule")
                                .primary()
                                .w_full()
                                .icon(IconName::Plus)
                                .label("New Rule")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    RuleEditorView::open_in_sheet(
                                        this.store.clone(),
                                        None,
                                        window,
                                        cx,
                                    );
                                })),
                        ),
                ),
            )
            .child(
                SidebarGroup::new("WORKSPACE").child(
                    SidebarMenu::new()
                        .child(
                            SidebarMenuItem::new("Automation Rules")
                                .icon(IconName::Zap)
                                .active(self.active_tab == ActiveTab::Rules)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(total_rules.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Rules;
                                    cx.notify();
                                })),
                        )
                        .child(
                            SidebarMenuItem::new("Devices & Profiles")
                                .icon(IconName::Cpu)
                                .active(self.active_tab == ActiveTab::Devices)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(device_count.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Devices;
                                    cx.notify();
                                })),
                        )
                        .child(
                            SidebarMenuItem::new("Activity Log")
                                .icon(IconName::Activity)
                                .active(self.active_tab == ActiveTab::Activity)
                                .suffix(move |_, _| {
                                    Tag::secondary().xsmall().child(activity_count.to_string())
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.active_tab = ActiveTab::Activity;
                                    cx.notify();
                                })),
                        ),
                ),
            )
            .footer(
                SidebarFooter::new().child(
                    v_flex()
                        .w_full()
                        .gap_3()
                        .pb_1()
                        .child(
                            Button::new("sidebar-all-off")
                                .danger()
                                .outline()
                                .small()
                                .w_full()
                                .icon(IconName::Power)
                                .label("Turn Off All LEDs")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        "Quick Action".to_string(),
                                        "Manual Turn Off".to_string(),
                                        RgbAction::TurnOff,
                                        DeviceTarget::All,
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            v_flex()
                                .gap_2p5()
                                .p_2p5()
                                .rounded(theme.radius_tokens().lg)
                                .bg(theme.background)
                                .border_1()
                                .border_color(theme.border)
                                .child(
                                    h_flex()
                                        .justify_between()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_medium()
                                                .text_color(theme.foreground)
                                                .child("Start on login"),
                                        )
                                        .child(
                                            Switch::new("autostart-switch")
                                                .small()
                                                .checked(self.autostart_enabled)
                                                .on_change(cx.listener(
                                                    |this, checked: &bool, window, cx| {
                                                        match autostart::set_autostart(*checked) {
                                                            Ok(()) => {
                                                                this.autostart_enabled = *checked;
                                                                push_toast(
                                                                    window,
                                                                    if *checked {
                                                                        "Start on login enabled"
                                                                    } else {
                                                                        "Start on login disabled"
                                                                    },
                                                                    false,
                                                                    cx,
                                                                );
                                                            }
                                                            Err(e) => {
                                                                this.autostart_enabled =
                                                                    autostart::get_autostart();
                                                                push_toast(
                                                                    window,
                                                                    format!("Autostart error: {e}"),
                                                                    true,
                                                                    cx,
                                                                );
                                                            }
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                )
                                .child(Separator::horizontal())
                                .child(
                                    h_flex()
                                        .gap_2()
                                        .items_center()
                                        .child(div().size(px(8.)).rounded_full().bg(if openrgb_ok {
                                            theme.success
                                        } else {
                                            theme.danger
                                        }))
                                        .child(
                                            div()
                                                .text_xs()
                                                .truncate()
                                                .flex_1()
                                                .text_color(theme.muted_foreground)
                                                .child(last_event),
                                        ),
                                ),
                        ),
                ),
            )
    }

    fn render_rules_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let all_rules = store_snap.all_rules();
        let known_devices = store_snap.devices.clone();
        let total_count = all_rules.len();

        let query = self.search_query.trim().to_lowercase();
        let can_reorder = query.is_empty() && self.filter == RuleFilter::All;

        let filtered: Vec<(usize, Rule)> = all_rules
            .into_iter()
            .enumerate()
            .filter(|(_, r)| match self.filter {
                RuleFilter::All => true,
                RuleFilter::Active => r.enabled,
                RuleFilter::Paused => !r.enabled,
            })
            .filter(|(_, r)| {
                if query.is_empty() {
                    return true;
                }
                let trig_str: String = r
                    .triggers
                    .iter()
                    .map(Trigger::label)
                    .collect::<Vec<_>>()
                    .join(" ");
                let hay = format!(
                    "{} {} {} {}",
                    r.name,
                    trig_str,
                    r.action.summary(),
                    r.device_target.summary(&known_devices)
                )
                .to_lowercase();
                hay.contains(&query)
            })
            .collect();

        let rule_cards: Vec<AnyElement> = filtered
            .into_iter()
            .map(|(orig_idx, rule)| {
                self.render_rule_card(
                    rule,
                    orig_idx,
                    total_count,
                    can_reorder,
                    &known_devices,
                    cx,
                )
                .into_any_element()
            })
            .collect();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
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
                                    .child("Automation Rules"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Evaluated top to bottom — the first matching enabled rule runs."),
                            ),
                    )
                    .when(total_count > 0, |this| {
                        this.child(
                            h_flex()
                                .gap_2()
                                .child(
                                    Button::new("enable-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Play)
                                        .label("Enable All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, true) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules enabled", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                )
                                .child(
                                    Button::new("pause-all-btn")
                                        .outline()
                                        .small()
                                        .icon(IconName::Pause)
                                        .label("Pause All")
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let handle = this.store.read(cx).rules.clone();
                                            match app_state::set_all_enabled(&handle, false) {
                                                Ok(()) => {
                                                    this.store.update(cx, |_, cx| cx.notify());
                                                    push_toast(window, "All rules paused", false, cx);
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                        })),
                                ),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search_input)
                                .small()
                                .cleanable(true)
                                .prefix(
                                    Icon::new(IconName::Search)
                                        .xsmall()
                                        .text_color(theme.muted_foreground),
                                ),
                        ),
                    )
                    .child(
                        TabBar::new("rule-filter-tabs")
                            .segmented()
                            .small()
                            .selected_index(self.filter.index())
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.filter = RuleFilter::from_index(*ix);
                                cx.notify();
                            }))
                            .child(Tab::new().label("All"))
                            .child(Tab::new().label("Active"))
                            .child(Tab::new().label("Paused")),
                    ),
            )
            .child(if total_count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new()
                            .border_1()
                            .header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .with_variant(EmptyMediaVariant::Icon)
                                            .child(Icon::new(IconName::Zap).large()),
                                    )
                                    .title(EmptyTitle::new().child("No RGB automation rules yet"))
                                    .description(EmptyDescription::new().child(
                                        "Create your first trigger → action rule to automatically turn off LEDs on screen lock, switch colors when a game launches, or follow a daily schedule.",
                                    )),
                            )
                            .child(
                                Button::new("empty-create-rule")
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label("Create First Rule")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        RuleEditorView::open_in_sheet(
                                            this.store.clone(),
                                            None,
                                            window,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .into_any_element()
            } else if rule_cards.is_empty() {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Search).large()),
                                )
                                .title(EmptyTitle::new().child("No matching rules"))
                                .description(EmptyDescription::new().child(
                                    "Try clearing your search query or switching the filter to All.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("rules-scroll-area")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2p5()
                    .children(rule_cards)
                    .into_any_element()
            })
    }

    fn render_rule_card(
        &self,
        rule: Rule,
        orig_idx: usize,
        total_count: usize,
        can_reorder: bool,
        known_devices: &[RgbDevice],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let hover_border = theme.primary.opacity(0.55);
        let rule_id = rule.id.clone();
        let rule_name = rule.name.clone();
        let enabled = rule.enabled;
        let can_up = can_reorder && orig_idx > 0;
        let can_down = can_reorder && orig_idx + 1 < total_count;

        let trigger_labels: Vec<String> = rule.triggers.iter().map(Trigger::label).collect();
        let primary_trigger = trigger_labels
            .first()
            .cloned()
            .unwrap_or_else(|| "No triggers".to_string());
        let extra_triggers = trigger_labels.len().saturating_sub(1);
        let all_triggers_str = trigger_labels.join(" · ");

        let action_summary = rule.action.summary();
        let device_summary = rule.device_target.summary(known_devices);

        let accent_color = if !enabled {
            theme.border
        } else {
            match &rule.action {
                RgbAction::SetColor { hex, .. } => hex_to_hsla(hex),
                RgbAction::LoadProfile { .. } => theme.primary,
                RgbAction::TurnOff => theme.muted_foreground,
            }
        };

        let id_up = rule_id.clone();
        let id_down = rule_id.clone();
        let id_toggle = rule_id.clone();
        let id_run = rule_id.clone();
        let id_edit = rule_id.clone();
        let id_del = rule_id.clone();
        let name_del = rule_name.clone();

        h_flex()
            .id(("rule-card", orig_idx))
            .w_full()
            .items_center()
            .gap_3()
            .pl_0()
            .pr_3()
            .py_3()
            .rounded(theme.radius_tokens().lg)
            .bg(theme.secondary.opacity(0.28))
            .border_1()
            .border_color(theme.border)
            .hover(move |s| s.border_color(hover_border))
            .overflow_hidden()
            .child(
                div()
                    .w(px(4.))
                    .h_full()
                    .min_h(px(46.))
                    .rounded_r_sm()
                    .bg(accent_color),
            )
            .child(
                v_flex()
                    .gap_0p5()
                    .child(
                        Button::new(("move-up", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronUp)
                            .disabled(!can_up)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_up, -1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    )
                    .child(
                        Button::new(("move-down", orig_idx))
                            .ghost()
                            .xsmall()
                            .icon(IconName::ChevronDown)
                            .disabled(!can_down)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                match app_state::move_rule(&handle, &id_down, 1) {
                                    Ok(true) => this.store.update(cx, |_, cx| cx.notify()),
                                    Ok(false) => {}
                                    Err(e) => push_toast(window, e, true, cx),
                                }
                            })),
                    ),
            )
            .child(
                Switch::new(("rule-switch", orig_idx))
                    .small()
                    .checked(enabled)
                    .on_change(cx.listener(move |this, _, window, cx| {
                        let handle = this.store.read(cx).rules.clone();
                        match app_state::toggle_rule(&handle, &id_toggle) {
                            Ok(_) => this.store.update(cx, |_, cx| cx.notify()),
                            Err(e) => push_toast(window, e, true, cx),
                        }
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_semibold()
                                    .truncate()
                                    .text_color(if enabled {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(rule_name),
                            )
                            .child(if enabled {
                                Tag::success().outline().xsmall().child("Active")
                            } else {
                                Tag::secondary().xsmall().child("Paused")
                            }),
                    )
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Tag::info().outline().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Zap).xsmall())
                                        .child(if extra_triggers > 0 {
                                            format!("{primary_trigger} +{extra_triggers}")
                                        } else {
                                            primary_trigger
                                        }),
                                ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("→"),
                            )
                            .child(match &rule.action {
                                RgbAction::SetColor { hex, percent } => {
                                    let dot = hex_scaled_to_hsla(hex, *percent);
                                    Tag::secondary().small().child(
                                        h_flex()
                                            .gap_1p5()
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(10.))
                                                    .rounded_full()
                                                    .bg(dot)
                                                    .border_1()
                                                    .border_color(theme.border),
                                            )
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::LoadProfile { .. } => {
                                    Tag::primary().outline().small().child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(Icon::new(IconName::Layers).xsmall())
                                            .child(action_summary),
                                    )
                                }
                                RgbAction::TurnOff => Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Power).xsmall())
                                        .child(action_summary),
                                ),
                            })
                            .child(
                                Tag::secondary().small().child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(Icon::new(IconName::Cpu).xsmall())
                                        .child(device_summary),
                                ),
                            ),
                    )
                    .when(extra_triggers > 0, |this| {
                        this.child(
                            div()
                                .text_xs()
                                .truncate()
                                .text_color(theme.muted_foreground)
                                .child(all_triggers_str),
                        )
                    }),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        Button::new(("run-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Play)
                            .label("Run")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_run) {
                                    execute_action_async(
                                        this.store.clone(),
                                        Some(window.window_handle()),
                                        r.name,
                                        "Manual Run".to_string(),
                                        r.action,
                                        r.device_target,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("edit-rule", orig_idx))
                            .outline()
                            .small()
                            .icon(IconName::Pencil)
                            .label("Edit")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let handle = this.store.read(cx).rules.clone();
                                if let Some(r) = app_state::get_rule_by_id(&handle, &id_edit) {
                                    RuleEditorView::open_in_sheet(
                                        this.store.clone(),
                                        Some(r),
                                        window,
                                        cx,
                                    );
                                }
                            })),
                    )
                    .child(
                        Button::new(("delete-rule", orig_idx))
                            .ghost()
                            .small()
                            .icon(Icon::new(IconName::Trash).text_color(theme.danger))
                            .tooltip("Delete rule")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let store = this.store.clone();
                                let del_id = id_del.clone();
                                let del_name = name_del.clone();
                                window.open_alert_dialog(cx, move |alert, _, _| {
                                    let store_ok = store.clone();
                                    let id_ok = del_id.clone();
                                    let name_ok = del_name.clone();
                                    alert
                                        .title("Delete Rule?")
                                        .description(format!(
                                            "Are you sure you want to permanently delete \"{del_name}\"?"
                                        ))
                                        .show_cancel(true)
                                        .ok_text("Delete")
                                        .ok_variant(ButtonVariant::Danger)
                                        .on_ok(move |_, window, cx| {
                                            let handle = store_ok.read(cx).rules.clone();
                                            match app_state::delete_rule(&handle, &id_ok) {
                                                Ok(()) => {
                                                    store_ok.update(cx, |_, cx| cx.notify());
                                                    push_toast(
                                                        window,
                                                        format!("Deleted rule \"{name_ok}\""),
                                                        false,
                                                        cx,
                                                    );
                                                }
                                                Err(e) => push_toast(window, e, true, cx),
                                            }
                                            true
                                        })
                                });
                            })),
                    ),
            )
    }

    fn render_devices_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let store_snap = self.store.read(cx);
        let openrgb_ok = store_snap.openrgb_available;
        let refreshing = store_snap.hardware_refreshing;
        let devices = store_snap.devices.clone();
        let profiles = store_snap.profiles.clone();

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
                                    .child("Inspect connected OpenRGB hardware, test individual devices, or apply saved profiles directly."),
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
                                                            .text_color(theme.muted_foreground)
                                                            .child(format!(
                                                                "OpenRGB device index {dev_id}"
                                                            )),
                                                    ),
                                            ),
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
                                                    let n = dev_name.clone();
                                                    div()
                                                        .id(("dev-dot", (dev_id as usize) * 10 + dot_i))
                                                        .cursor_pointer()
                                                        .size(px(22.))
                                                        .rounded_full()
                                                        .bg(hex_to_hsla(hex))
                                                        .border_1()
                                                        .border_color(theme.border)
                                                        .on_click(cx.listener(
                                                            move |this, _, window, cx| {
                                                                execute_action_async(
                                                                    this.store.clone(),
                                                                    Some(window.window_handle()),
                                                                    format!("Device: {n}"),
                                                                    "Direct Color Test".to_string(),
                                                                    RgbAction::SetColor {
                                                                        hex: hex.to_string(),
                                                                        percent: 100,
                                                                    },
                                                                    DeviceTarget::Specific {
                                                                        ids: vec![dev_id],
                                                                    },
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                }),
                                            )
                                            .child(
                                                Button::new(("dev-off", dev_id as usize))
                                                    .outline()
                                                    .small()
                                                    .icon(IconName::Power)
                                                    .label("Off")
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            execute_action_async(
                                                                this.store.clone(),
                                                                Some(window.window_handle()),
                                                                format!("Device: {name_off}"),
                                                                "Direct Control".to_string(),
                                                                RgbAction::TurnOff,
                                                                DeviceTarget::Specific {
                                                                    ids: vec![dev_id],
                                                                },
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                            ),
                                    )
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

    fn render_activity_tab(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let entries = self.store.read(cx).activity.clone();
        let has_entries = !entries.is_empty();

        v_flex()
            .size_full()
            .p_6()
            .gap_4()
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
                                    .child("Live Activity Log"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child("Real-time record of triggered rules, manual runs, and OpenRGB execution results."),
                            ),
                    )
                    .child(
                        Button::new("clear-log-btn")
                            .outline()
                            .small()
                            .icon(IconName::Trash)
                            .label("Clear Log")
                            .disabled(!has_entries)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.store.update(cx, |s, cx| s.clear_activity(cx));
                                push_toast(window, "Activity log cleared", false, cx);
                            })),
                    ),
            )
            .child(if !has_entries {
                div()
                    .flex_1()
                    .flex()
                    .child(
                        Empty::new().border_1().header(
                            EmptyHeader::new()
                                .media(
                                    EmptyMedia::new()
                                        .with_variant(EmptyMediaVariant::Icon)
                                        .child(Icon::new(IconName::Activity).large()),
                                )
                                .title(EmptyTitle::new().child("No rule executions recorded yet"))
                                .description(EmptyDescription::new().child(
                                    "Background DBus, process, idle, and schedule watchers are active. Events will appear here as rules fire.",
                                )),
                        ),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .id("activity-scroll")
                    .flex_1()
                    .overflow_y_scrollbar()
                    .pr_2()
                    .gap_2()
                    .children(entries.into_iter().enumerate().map(|(idx, entry)| {
                        let is_err = entry.error.is_some();
                        v_flex()
                            .id(("act-row", idx))
                            .gap_1p5()
                            .p_3()
                            .rounded(theme.radius_tokens().lg)
                            .bg(theme.secondary.opacity(0.28))
                            .border_1()
                            .border_color(if is_err {
                                theme.danger.opacity(0.6)
                            } else {
                                theme.border
                            })
                            .child(
                                h_flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .gap_2()
                                            .items_center()
                                            .min_w_0()
                                            .flex_1()
                                            .child(div().size(px(8.)).rounded_full().bg(
                                                if is_err { theme.danger } else { theme.success },
                                            ))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(theme.muted_foreground)
                                                    .child(entry.timestamp),
                                            )
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_semibold()
                                                    .truncate()
                                                    .text_color(theme.foreground)
                                                    .child(entry.rule_name),
                                            ),
                                    )
                                    .child(if is_err {
                                        Tag::danger().outline().xsmall().child("Failed")
                                    } else {
                                        Tag::success().outline().xsmall().child("Executed")
                                    }),
                            )
                            .child(
                                h_flex()
                                    .pl_4()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(entry.trigger_label),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child("→"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .text_color(theme.foreground)
                                            .child(entry.action_label),
                                    ),
                            )
                            .when_some(entry.error, |this, err| {
                                this.child(
                                    div()
                                        .ml_4()
                                        .p_2()
                                        .rounded(theme.radius_tokens().sm)
                                        .bg(theme.danger.opacity(0.12))
                                        .text_xs()
                                        .text_color(theme.danger)
                                        .child(err),
                                )
                            })
                    }))
                    .into_any_element()
            })
    }
}

impl Render for AppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        v_flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(self.render_title_bar(cx))
            .child(
                div().w_full().h(px(2.)).bg(linear_gradient(
                    90.,
                    linear_color_stop(rgb(0xef4444), 0.0),
                    linear_color_stop(rgb(0x6366f1), 1.0),
                )),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().h_full().child(match self.active_tab {
                        ActiveTab::Rules => self.render_rules_tab(cx).into_any_element(),
                        ActiveTab::Devices => self.render_devices_tab(cx).into_any_element(),
                        ActiveTab::Activity => self.render_activity_tab(cx).into_any_element(),
                    })),
            )
    }
}
