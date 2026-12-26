use super::VisibleTrackWindow;
use crate::{
    consts::{
        state_ids::METRONOME_TRACK_ID,
        state_track::{TRACK_FOLDER_HEADER_HEIGHT, TRACK_SUBTRACK_GAP},
        workspace::TRACK_SEARCH_HEIGHT,
    },
    menu,
    message::{Message, MidiLaneChannelSelection, Show, TrackAutomationTarget},
    state::{State, StateData, TrackLaneLayout},
    style, view_api,
};
use maolan_widgets::iced::{
    Alignment, Background, Border, Color, Element, Length, Point, Theme,
    widget::{
        Column, Row, Space, Stack, button, column, container, lazy, mouse_area, pick_list, pin,
        row, scrollable, text, text_input,
    },
};
use maolan_widgets::iced_drop::droppable;
use maolan_widgets::iced_fonts::lucide::{audio_waveform, disc, settings};
use maolan_widgets::{
    horizontal_meter::{horizontal_meter, total_height as meter_total_height},
    horizontal_slider::horizontal_slider,
};
use std::{
    hash::{Hash, Hasher},
    sync::Arc,
};

#[derive(Debug, Default)]
pub struct Tracks {
    state: State,
}

#[derive(Clone)]
struct VisibleAutomationLane {
    target: TrackAutomationTarget,
    points_len: usize,
}

fn automation_target_current_value(
    target: &TrackAutomationTarget,
    level: f32,
    balance: f32,
) -> f32 {
    match target {
        TrackAutomationTarget::Volume => level,
        TrackAutomationTarget::Balance => balance,
        _ => {
            let (min, max) = target.default_range();
            (min + max) / 2.0
        }
    }
}

fn automation_target_set_message(
    target: &TrackAutomationTarget,
    track_name: String,
    value: f32,
) -> Option<Message> {
    match target {
        TrackAutomationTarget::Volume => Some(view_api::track_level(track_name, value)),
        TrackAutomationTarget::Balance => Some(view_api::track_balance(track_name, value)),
        TrackAutomationTarget::MidiCc { channel, cc } => Some(view_api::track_midi_cc(
            track_name,
            *channel,
            *cc,
            value.round().clamp(0.0, 127.0) as u8,
        )),
        TrackAutomationTarget::ClapParameter {
            instance_id,
            param_id,
            ..
        } => Some(view_api::track_set_clap_parameter(
            track_name,
            *instance_id,
            *param_id,
            value as f64,
        )),
        TrackAutomationTarget::Vst3Parameter {
            instance_id,
            param_id,
        } => Some(view_api::track_set_vst3_parameter(
            track_name,
            *instance_id,
            *param_id,
            value,
        )),
        #[cfg(target_os = "macos")]
        TrackAutomationTarget::AuParameter {
            instance_id,
            param_index,
        } => Some(view_api::track_set_au_parameter(
            track_name,
            *instance_id,
            *param_index,
            value,
        )),
        #[cfg(unix)]
        TrackAutomationTarget::Lv2Parameter {
            instance_id, index, ..
        } => Some(view_api::track_set_lv2_control_value(
            track_name,
            *instance_id,
            *index,
            value,
        )),
        #[cfg(not(unix))]
        TrackAutomationTarget::Lv2Parameter { .. } => None,
        TrackAutomationTarget::MixOsc { .. } => None,
    }
}

fn automation_lane_header_control(
    track_name: String,
    level: f32,
    balance: f32,
    lane: &VisibleAutomationLane,
    selected_modulator: Option<&crate::state::Modulator>,
) -> Element<'static, Message> {
    let target = lane.target.clone();
    let target_for_slider = target.clone();
    let (min, max) = target.default_range();
    let value = automation_target_current_value(&target, level, balance);
    let track_name_for_slider = track_name.clone();
    let slider = horizontal_slider(min..=max, value, move |v| {
        automation_target_set_message(&target_for_slider, track_name_for_slider.clone(), v)
            .unwrap_or(Message::DeselectClips)
    })
    .width(Length::Fill)
    .height(Length::Fixed(12.0));
    let label = text(format!("{}", target))
        .size(9)
        .width(Length::Fixed(70.0));
    let base: Element<'static, Message> = row![label, slider]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into();

    let Some(m) = selected_modulator else {
        return base;
    };
    let assigned = m
        .targets
        .iter()
        .any(|t| t.matches_target(&track_name, &target));
    let show_message = Message::ModulatorTargetShow {
        modulator_id: m.id,
        track_name,
        target,
    };
    Stack::new()
        .push(base)
        .push(
            mouse_area(
                container(Space::new().width(Length::Fill).height(Length::Fill))
                    .style(move |_theme| crate::style::mixer::modulator_target(assigned)),
            )
            .on_press(show_message),
        )
        .into()
}

#[derive(Clone, Default)]
struct TrackViewData {
    name: String,
    drop_before: bool,
    drop_into: bool,
    dragging: bool,
    height: f32,
    layout: TrackLaneLayout,
    selected: bool,
    resize_hovered: bool,
    armed: bool,
    frozen: bool,
    muted: bool,
    phase_inverted: bool,
    soloed: bool,
    solo_upstream: bool,
    is_master: bool,
    input_monitor: Vec<bool>,
    disk_monitor: Vec<bool>,
    midi_input_monitor: Vec<bool>,
    midi_disk_monitor: Vec<bool>,
    audio_ins: usize,
    audio_outs: usize,
    primary_audio_ins: usize,
    primary_audio_outs: usize,
    midi_ins: usize,
    midi_outs: usize,
    setup_open: bool,
    midi_lane_channels: Vec<Option<u8>>,
    level: f32,
    balance: f32,
    meter_out_db: Option<Vec<f32>>,
    automation_mode: String,
    visible_automation_lanes: Vec<VisibleAutomationLane>,
    midi_learn_vol: bool,
    midi_learn_bal: bool,
    midi_learn_mute: bool,
    midi_learn_solo: bool,
    midi_learn_arm: bool,
    midi_learn_input_monitor: bool,
    midi_learn_disk_monitor: bool,
    color: Option<maolan_widgets::iced::Color>,
    is_folder: bool,
    folder_open: bool,
    folder_depth: usize,
    parent_track: Option<String>,
    visible_height: f32,
    hidden: bool,
    effective_muted: bool,
    effective_soloed: bool,
}

fn track_drop_gap(active: bool) -> Element<'static, Message> {
    container(Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(if active { 20.0 } else { 0.0 }))
        .style(move |_theme| container::Style {
            border: Border {
                color: Color::from_rgba(1.0, 0.92, 0.18, 0.98),
                width: if active { 2.0 } else { 0.0 },
                radius: 3.0.into(),
            },
            ..container::Style::default()
        })
        .into()
}

fn context_menu_panel_style(theme: &Theme) -> container::Style {
    let palette = theme.extended_palette();
    container::Style {
        background: Some(Background::Color(palette.background.weak.color)),
        border: Border {
            color: palette.background.strong.color,
            width: 1.0,
            radius: 6.0.into(),
        },
        ..container::Style::default()
    }
}

fn context_menu_panel(
    items: Vec<Element<'static, Message>>,
    width: f32,
) -> Element<'static, Message> {
    container(Column::with_children(items).spacing(2))
        .width(Length::Fixed(width))
        .padding(6)
        .style(context_menu_panel_style)
        .into()
}

fn context_menu_scrollable_panel(
    items: Vec<Element<'static, Message>>,
    width: f32,
    max_height: f32,
) -> Element<'static, Message> {
    container(scrollable(Column::with_children(items).spacing(2)).height(Length::Fixed(max_height)))
        .width(Length::Fixed(width))
        .padding(6)
        .style(context_menu_panel_style)
        .into()
}

fn context_submenu_item(
    label: String,
    submenu: crate::state::TrackContextSubmenu,
    active: bool,
) -> Element<'static, Message> {
    let item = menu::submenu(label, Message::None);
    mouse_area(
        container(item)
            .style(move |_theme| style::menu_submenu_background(active))
            .width(Length::Fill)
            .height(Length::Shrink),
    )
    .on_enter(Message::TrackContextMenuSubmenuOpen(submenu.clone()))
    .into()
}

type MixOscAutomationGroup = (String, Vec<(String, TrackAutomationTarget)>);

fn mixosc_automation_targets(addr: &str) -> Vec<MixOscAutomationGroup> {
    use mixosc::parameters::path;
    let mut groups: Vec<MixOscAutomationGroup> = Vec::new();

    for ch in 1..=32u8 {
        groups.push((
            format!("Ch {ch:02}"),
            vec![
                (
                    "Fader".to_string(),
                    TrackAutomationTarget::MixOsc {
                        addr: addr.to_string(),
                        path: path::ch_mix_fader(ch),
                    },
                ),
                (
                    "Pan".to_string(),
                    TrackAutomationTarget::MixOsc {
                        addr: addr.to_string(),
                        path: path::ch_mix_pan_2(ch),
                    },
                ),
                (
                    "Mute".to_string(),
                    TrackAutomationTarget::MixOsc {
                        addr: addr.to_string(),
                        path: path::ch_mix_on(ch),
                    },
                ),
            ],
        ));
    }

    for bus in 1..=16u8 {
        groups.push((
            format!("Bus {bus:02}"),
            vec![(
                "Fader".to_string(),
                TrackAutomationTarget::MixOsc {
                    addr: addr.to_string(),
                    path: path::bus_mix_fader(bus),
                },
            )],
        ));
    }

    groups.push((
        "Main".to_string(),
        vec![
            (
                "ST Fader".to_string(),
                TrackAutomationTarget::MixOsc {
                    addr: addr.to_string(),
                    path: path::main_st_mix_fader(),
                },
            ),
            (
                "M Fader".to_string(),
                TrackAutomationTarget::MixOsc {
                    addr: addr.to_string(),
                    path: path::main_m_mix_fader(),
                },
            ),
        ],
    ));

    groups
}

pub(super) fn track_context_menu_overlay(
    state: &StateData,
    max_y: f32,
    selected_modulator: Option<&crate::state::Modulator>,
) -> Option<(Point, Element<'static, Message>)> {
    let menu_state = state.track_context_menu.as_ref()?;
    let track = state
        .tracks
        .iter()
        .find(|track| track.name == menu_state.track_name)?;

    let mut top = 0.0_f32;
    for t in state
        .tracks
        .iter()
        .filter(|track| track.name != METRONOME_TRACK_ID)
    {
        if t.name == track.name {
            break;
        }
        top += t.height;
    }

    let track_name = track.name.clone();
    let freeze_supported = track.midi.ins == 0;
    let mut items = vec![context_submenu_item(
        "Automation".to_string(),
        crate::state::TrackContextSubmenu::Automation,
        menu_state.submenu == Some(crate::state::TrackContextSubmenu::Automation),
    )];

    items.extend(vec![
        menu::menu_item(
            "Settings",
            Message::Show(Show::TrackSettings {
                track_name: track_name.clone(),
                input_latency: String::new(),
                output_latency: String::new(),
            }),
        ),
        menu::menu_item("Rename", Message::TrackRenameShow(track_name.clone())),
        menu::menu_item(
            format!("Automation Mode: {}", track.automation_mode),
            Message::TrackAutomationCycleMode {
                track_name: track_name.clone(),
            },
        ),
        menu::menu_item(
            "Save as template",
            Message::TrackTemplateSaveShow(track_name.clone()),
        ),
        menu::menu_item(
            "Apply template",
            Message::Show(Show::ApplyTemplate {
                track_name: track_name.clone(),
            }),
        ),
        menu::menu_item("Add Return", Message::TrackAddReturn(track_name.clone())),
        menu::menu_item("Add Send", Message::TrackAddSend(track_name.clone())),
        menu::menu_item(
            "MPE Configuration",
            Message::MpeConfigShow {
                track_name: track_name.clone(),
            },
        ),
        menu::menu_item(
            "MIDI Learn Volume",
            view_api::track_midi_learn_volume(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Balance",
            view_api::track_midi_learn_balance(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Mute",
            view_api::track_midi_learn_mute(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Solo",
            view_api::track_midi_learn_solo(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Arm",
            view_api::track_midi_learn_arm(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Input Monitor",
            view_api::track_midi_learn_input_monitor(track_name.clone()),
        ),
        menu::menu_item(
            "MIDI Learn Disk Monitor",
            view_api::track_midi_learn_disk_monitor(track_name.clone()),
        ),
    ]);

    if let Some(modulator) = selected_modulator {
        let mut modulator_items = Vec::new();
        for target in [
            TrackAutomationTarget::Volume,
            TrackAutomationTarget::Balance,
        ]
        .iter()
        .cloned()
        {
            if !target.is_modulatable() {
                continue;
            }
            let is_assigned = modulator
                .targets
                .iter()
                .any(|t| t.matches_target(&track_name, &target));
            modulator_items.push(menu::menu_item(
                format!(
                    "Modulator {} {} {}",
                    modulator.name,
                    if is_assigned { "✓" } else { " " },
                    target
                ),
                Message::ModulatorTargetShow {
                    modulator_id: modulator.id,
                    track_name: track_name.clone(),
                    target,
                },
            ));
        }
        for lane in track.automation_lanes.iter().filter(|lane| lane.visible) {
            if !lane.target.is_modulatable() {
                continue;
            }
            if matches!(
                lane.target,
                TrackAutomationTarget::Volume | TrackAutomationTarget::Balance
            ) {
                continue;
            }
            let target = lane.target.clone();
            let is_assigned = modulator
                .targets
                .iter()
                .any(|t| t.matches_target(&track_name, &target));
            modulator_items.push(menu::menu_item(
                format!(
                    "Modulator {} {} {}",
                    modulator.name,
                    if is_assigned { "✓" } else { " " },
                    target
                ),
                Message::ModulatorTargetShow {
                    modulator_id: modulator.id,
                    track_name: track_name.clone(),
                    target,
                },
            ));
        }
        items.extend(modulator_items);
    }

    if track.primary_audio_outs() == 2 && !track.is_folder && track.parent_track.is_none() {
        items.push(menu::menu_item(
            if track.is_master {
                "Unmaster"
            } else {
                "Master"
            },
            view_api::track_toggle_master(track_name.clone()),
        ));
    }

    items.push(menu::menu_item(
        "Color",
        Message::Show(Show::TrackColor {
            track_name: track_name.clone(),
        }),
    ));

    if freeze_supported {
        items.push(menu::menu_item(
            if track.frozen { "Unfreeze" } else { "Freeze" },
            Message::TrackFreezeToggle {
                track_name: track_name.clone(),
            },
        ));
        if track.frozen {
            items.push(menu::menu_item(
                "Flatten",
                Message::TrackFreezeFlatten {
                    track_name: track_name.clone(),
                },
            ));
        }
    }

    if !track.is_folder
        && !track.is_master
        && let Some(ref current_parent) = track.parent_track
    {
        items.push(menu::menu_item(
            format!("Remove from Folder ({})", current_parent),
            Message::TrackSetParent {
                track_name: track_name.clone(),
                parent_name: None,
            },
        ));
    }

    if track.midi_learn_volume.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Volume",
            view_api::track_midi_learn_clear_volume(track_name.clone()),
        ));
    }
    if track.midi_learn_balance.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Balance",
            view_api::track_midi_learn_clear_balance(track_name.clone()),
        ));
    }
    if track.midi_learn_mute.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Mute",
            view_api::track_midi_learn_clear_mute(track_name.clone()),
        ));
    }
    if track.midi_learn_solo.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Solo",
            view_api::track_midi_learn_clear_solo(track_name.clone()),
        ));
    }
    if track.midi_learn_arm.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Arm",
            view_api::track_midi_learn_clear_arm(track_name.clone()),
        ));
    }
    if track.midi_learn_input_monitor.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Input Monitor",
            view_api::track_midi_learn_clear_input_monitor(track_name.clone()),
        ));
    }
    if track.midi_learn_disk_monitor.is_some() {
        items.push(menu::menu_item(
            "Clear MIDI Learn Disk Monitor",
            view_api::track_midi_learn_clear_disk_monitor(track_name.clone()),
        ));
    }

    let is_automation_visible = |target: &TrackAutomationTarget| {
        track
            .automation_lanes
            .iter()
            .any(|lane| lane.target == *target && lane.visible)
    };
    let automation_menu_item =
        |label: String, target: TrackAutomationTarget| -> Element<'static, Message> {
            let visible = is_automation_visible(&target);
            menu::menu_item(
                format!("{} {}", if visible { "✓" } else { " " }, label),
                Message::TrackAutomationToggleLane {
                    track_name: track_name.clone(),
                    target,
                },
            )
        };

    let mut automation_items: Vec<Element<'static, Message>> = Vec::new();
    let mut plugin_submenu_items: Vec<Element<'static, Message>> = Vec::new();
    let mut midi_submenu_items: Vec<Element<'static, Message>> = Vec::new();
    let mut mixosc_group_items: Vec<Element<'static, Message>> = Vec::new();

    if let Some(addr) = track.mixosc_addr.as_ref() {
        for (group, params) in mixosc_automation_targets(addr) {
            let group_key = crate::state::TrackContextSubmenu::MixOscGroup(group.clone());
            let is_active = menu_state.submenu == Some(group_key.clone());
            automation_items.push(context_submenu_item(group, group_key, is_active));
            if is_active {
                for (label, target) in params {
                    mixosc_group_items.push(automation_menu_item(label, target));
                }
            }
        }
    } else {
        automation_items.push(automation_menu_item(
            "Volume".to_string(),
            TrackAutomationTarget::Volume,
        ));
        automation_items.push(automation_menu_item(
            "Balance".to_string(),
            TrackAutomationTarget::Balance,
        ));

        if let Some((plugins, _)) = state.plugin_graphs_by_track.get(&track_name) {
            for plugin in plugins {
                if plugin.format.eq_ignore_ascii_case("LV2") && !cfg!(unix) {
                    continue;
                }
                let plugin_submenu_key = crate::state::TrackContextSubmenu::Plugin {
                    instance_id: plugin.instance_id,
                    format: plugin.format.clone(),
                };
                let is_active = menu_state.submenu == Some(plugin_submenu_key.clone());
                automation_items.push(context_submenu_item(
                    plugin.name.clone(),
                    plugin_submenu_key.clone(),
                    is_active,
                ));
                if is_active {
                    if let Some(cached) = state
                        .plugin_parameters_by_track
                        .get(&track_name)
                        .and_then(|cache| cache.get(&plugin.instance_id))
                    {
                        for param in cached {
                            let target = if plugin.format.eq_ignore_ascii_case("CLAP") {
                                TrackAutomationTarget::ClapParameter {
                                    instance_id: plugin.instance_id,
                                    param_id: param.param_id,
                                    min: param.min,
                                    max: param.max,
                                }
                            } else if plugin.format.eq_ignore_ascii_case("VST3") {
                                TrackAutomationTarget::Vst3Parameter {
                                    instance_id: plugin.instance_id,
                                    param_id: param.param_id,
                                }
                            } else {
                                #[cfg(target_os = "macos")]
                                {
                                    TrackAutomationTarget::AuParameter {
                                        instance_id: plugin.instance_id,
                                        param_index: param.param_id,
                                    }
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    continue;
                                }
                            };
                            plugin_submenu_items
                                .push(automation_menu_item(param.name.clone(), target));
                        }
                    } else {
                        plugin_submenu_items
                            .push(menu::menu_item("Loading parameters...", Message::None));
                    }
                }
            }
        }

        let has_midi = track.midi.ins > 0 || track.midi.outs > 0;
        if has_midi {
            automation_items.push(context_submenu_item(
                "MIDI".to_string(),
                crate::state::TrackContextSubmenu::Midi,
                menu_state.submenu == Some(crate::state::TrackContextSubmenu::Midi),
            ));
            if menu_state.submenu == Some(crate::state::TrackContextSubmenu::Midi) {
                for cc in 0u8..=127 {
                    let name = crate::midi::standard_cc_name(cc);
                    let label = if name.is_empty() {
                        format!("CC{}", cc)
                    } else {
                        format!("CC{} - {}", cc, name)
                    };
                    midi_submenu_items.push(automation_menu_item(
                        label,
                        TrackAutomationTarget::MidiCc { channel: 0, cc },
                    ));
                }
            }
        }
    }

    let menu_height = items.len() as f32 * 32.0 + 10.0;

    let main_panel = context_menu_panel(items, 220.0);
    let mut panels = vec![main_panel];
    if menu_state.submenu.is_some() {
        if track.mixosc_addr.is_some() {
            let automation_max_height = (max_y - 20.0).clamp(200.0, 500.0);
            panels.push(context_menu_scrollable_panel(
                automation_items,
                220.0,
                automation_max_height,
            ));
        } else {
            panels.push(context_menu_panel(automation_items, 220.0));
        }
    }
    if menu_state
        .submenu
        .as_ref()
        .is_some_and(|s| matches!(s, crate::state::TrackContextSubmenu::Plugin { .. }))
    {
        panels.push(context_menu_panel(plugin_submenu_items, 260.0));
    }
    if menu_state
        .submenu
        .as_ref()
        .is_some_and(|s| matches!(s, crate::state::TrackContextSubmenu::Midi))
    {
        let midi_max_height = (max_y - 20.0).clamp(200.0, 500.0);
        panels.push(context_menu_scrollable_panel(
            midi_submenu_items,
            280.0,
            midi_max_height,
        ));
    }
    if menu_state
        .submenu
        .as_ref()
        .is_some_and(|s| matches!(s, crate::state::TrackContextSubmenu::MixOscGroup(_)))
    {
        let mixosc_group_max_height = (max_y - 20.0).clamp(200.0, 500.0);
        panels.push(context_menu_scrollable_panel(
            mixosc_group_items,
            220.0,
            mixosc_group_max_height,
        ));
    }

    let mut y = (top + menu_state.anchor.y).max(0.0);
    if y + menu_height > max_y {
        y = (max_y - menu_height).max(0.0);
    }

    let combined = Row::with_children(panels).spacing(4).into();
    Some((Point::new(menu_state.anchor.x.max(0.0), y), combined))
}

struct TrackNode {
    index: usize,
    data: TrackViewData,
    children: Vec<TrackNode>,
}

impl Tracks {
    pub fn new(state: State) -> Self {
        Self { state }
    }

    fn trim_with_ellipsis(value: &str, max_chars: usize) -> String {
        if value.chars().count() <= max_chars {
            return value.to_string();
        }
        value.chars().take(max_chars).collect()
    }

    fn track_row_render_hash(
        track: &TrackViewData,
        track_width_px: f32,
        row_index: usize,
        selected_modulator: Option<&crate::state::Modulator>,
    ) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        row_index.hash(&mut hasher);
        track_width_px.to_bits().hash(&mut hasher);
        track.name.hash(&mut hasher);
        track.drop_before.hash(&mut hasher);
        track.drop_into.hash(&mut hasher);
        track.dragging.hash(&mut hasher);
        track.height.to_bits().hash(&mut hasher);
        track.layout.header_height.to_bits().hash(&mut hasher);
        for h in &track.layout.lane_heights {
            h.to_bits().hash(&mut hasher);
        }
        track.layout.audio_lanes.hash(&mut hasher);
        track.layout.midi_lanes.hash(&mut hasher);
        track.layout.automation_lanes.hash(&mut hasher);
        track.selected.hash(&mut hasher);
        track.resize_hovered.hash(&mut hasher);
        track.armed.hash(&mut hasher);
        track.frozen.hash(&mut hasher);
        track.muted.hash(&mut hasher);
        track.phase_inverted.hash(&mut hasher);
        track.soloed.hash(&mut hasher);
        track.solo_upstream.hash(&mut hasher);
        track.input_monitor.hash(&mut hasher);
        track.disk_monitor.hash(&mut hasher);
        track.midi_input_monitor.hash(&mut hasher);
        track.midi_disk_monitor.hash(&mut hasher);
        track.audio_ins.hash(&mut hasher);
        track.audio_outs.hash(&mut hasher);
        track.primary_audio_ins.hash(&mut hasher);
        track.primary_audio_outs.hash(&mut hasher);
        track.midi_ins.hash(&mut hasher);
        track.midi_outs.hash(&mut hasher);
        track.setup_open.hash(&mut hasher);
        track.midi_lane_channels.hash(&mut hasher);
        track.level.to_bits().hash(&mut hasher);
        track.balance.to_bits().hash(&mut hasher);
        track.automation_mode.hash(&mut hasher);
        track.midi_learn_vol.hash(&mut hasher);
        track.midi_learn_bal.hash(&mut hasher);
        track.midi_learn_mute.hash(&mut hasher);
        track.midi_learn_solo.hash(&mut hasher);
        track.midi_learn_arm.hash(&mut hasher);
        track.midi_learn_input_monitor.hash(&mut hasher);
        track.midi_learn_disk_monitor.hash(&mut hasher);
        track.visible_automation_lanes.len().hash(&mut hasher);
        for lane in &track.visible_automation_lanes {
            std::mem::discriminant(&lane.target).hash(&mut hasher);
            match &lane.target {
                TrackAutomationTarget::Volume | TrackAutomationTarget::Balance => {}
                TrackAutomationTarget::MidiCc { channel, cc } => {
                    channel.hash(&mut hasher);
                    cc.hash(&mut hasher);
                }
                TrackAutomationTarget::Lv2Parameter {
                    instance_id,
                    index,
                    min,
                    max,
                } => {
                    instance_id.hash(&mut hasher);
                    index.hash(&mut hasher);
                    min.to_bits().hash(&mut hasher);
                    max.to_bits().hash(&mut hasher);
                }
                TrackAutomationTarget::Vst3Parameter {
                    instance_id,
                    param_id,
                } => {
                    instance_id.hash(&mut hasher);
                    param_id.hash(&mut hasher);
                }
                #[cfg(target_os = "macos")]
                TrackAutomationTarget::AuParameter {
                    instance_id,
                    param_index,
                } => {
                    instance_id.hash(&mut hasher);
                    param_index.hash(&mut hasher);
                }
                TrackAutomationTarget::ClapParameter {
                    instance_id,
                    param_id,
                    min,
                    max,
                } => {
                    instance_id.hash(&mut hasher);
                    param_id.hash(&mut hasher);
                    min.to_bits().hash(&mut hasher);
                    max.to_bits().hash(&mut hasher);
                }
                TrackAutomationTarget::MixOsc { addr, path } => {
                    addr.hash(&mut hasher);
                    path.hash(&mut hasher);
                }
            }
            lane.points_len.hash(&mut hasher);
        }
        if let Some(m) = selected_modulator {
            m.id.hash(&mut hasher);
            for lane in &track.visible_automation_lanes {
                let assigned = m
                    .targets
                    .iter()
                    .any(|t| t.matches_target(&track.name, &lane.target));
                assigned.hash(&mut hasher);
            }
        }
        if let Some(color) = track.color {
            color.r.to_bits().hash(&mut hasher);
            color.g.to_bits().hash(&mut hasher);
            color.b.to_bits().hash(&mut hasher);
            color.a.to_bits().hash(&mut hasher);
        } else {
            0u8.hash(&mut hasher);
        }
        track.is_folder.hash(&mut hasher);
        track.folder_open.hash(&mut hasher);
        track.folder_depth.hash(&mut hasher);
        if let Some(parent) = &track.parent_track {
            parent.hash(&mut hasher);
        }
        track.visible_height.to_bits().hash(&mut hasher);
        track.hidden.hash(&mut hasher);
        track.effective_muted.hash(&mut hasher);
        track.effective_soloed.hash(&mut hasher);
        hasher.finish()
    }

    fn info_badge(label: String, accent: bool) -> Element<'static, Message> {
        container(text(label).size(9))
            .padding([2, 5])
            .style(move |_theme| container::Style {
                background: Some(Background::Color(if accent {
                    Color::from_rgba(0.34, 0.48, 0.69, 0.88)
                } else {
                    Color::from_rgba(0.16, 0.19, 0.25, 0.95)
                })),
                border: Border {
                    color: Color::from_rgba(0.62, 0.74, 0.9, if accent { 0.55 } else { 0.18 }),
                    width: 1.0,
                    radius: 5.0.into(),
                },
                text_color: Some(if accent {
                    Color::WHITE
                } else {
                    Color::from_rgb(0.82, 0.86, 0.93)
                }),
                ..container::Style::default()
            })
            .into()
    }

    fn render_track_row(
        track: TrackViewData,
        track_width_px: f32,
        index: usize,
        selected_modulator: Option<&crate::state::Modulator>,
        children: Vec<Element<'static, Message>>,
    ) -> Element<'static, Message> {
        let selected = track.selected;
        let height = track.height;
        let visible_height = track.visible_height;
        let (outer_body_bg, header_bg, _inner_body_bg) = if let Some(color) = track.color {
            let with_alpha = |c: Color, a: f32| Color::from_rgba(c.r, c.g, c.b, a);
            if selected {
                (
                    with_alpha(style::mixer::brighten(color, 0.02), 0.98),
                    with_alpha(style::mixer::brighten(color, 0.12), 0.98),
                    with_alpha(style::mixer::brighten(color, 0.05), 0.98),
                )
            } else {
                (
                    with_alpha(style::mixer::darken(color, 0.06), 0.96),
                    with_alpha(style::mixer::brighten(color, 0.04), 0.96),
                    with_alpha(color, 0.96),
                )
            }
        } else {
            if selected {
                (
                    Color::from_rgba(0.10, 0.14, 0.22, 0.98),
                    Color::from_rgba(0.28, 0.39, 0.56, 0.98),
                    Color::from_rgba(0.13, 0.18, 0.27, 0.98),
                )
            } else {
                (
                    Color::from_rgba(0.08, 0.10, 0.16, 0.96),
                    Color::from_rgba(0.18, 0.22, 0.30, 0.96),
                    Color::from_rgba(0.11, 0.14, 0.20, 0.96),
                )
            }
        };

        let midi_learn_vol = track.midi_learn_vol;
        let midi_learn_bal = track.midi_learn_bal;
        let midi_learn_mute = track.midi_learn_mute;
        let midi_learn_solo = track.midi_learn_solo;
        let midi_learn_arm = track.midi_learn_arm;
        let midi_learn_input_monitor = track.midi_learn_input_monitor;
        let midi_learn_disk_monitor = track.midi_learn_disk_monitor;
        let layout = track.layout.clone();
        let lane_h = layout.representative_height().max(12.0);

        let max_name_chars = (((track_width_px - 98.0) / 7.0).floor() as i32).clamp(10, 64);
        let learn_count = [
            midi_learn_vol,
            midi_learn_bal,
            midi_learn_mute,
            midi_learn_solo,
            midi_learn_arm,
            midi_learn_input_monitor,
            midi_learn_disk_monitor,
        ]
        .iter()
        .filter(|bound| **bound)
        .count();
        let resize_handle_height = 6.0;
        let mut title_badges = row![].spacing(4).align_y(Alignment::Center);
        if track.frozen {
            title_badges = title_badges.push(Self::info_badge("FRZ".to_string(), false));
        }
        if learn_count > 0 {
            title_badges =
                title_badges.push(Self::info_badge(format!("CC {}", learn_count), false));
        }

        let folder_toggle: Element<'static, Message> = if track.is_folder {
            let icon = if track.folder_open { "▼" } else { "▶" };
            button(
                container(text(icon).size(11))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .padding(0)
            .style(|theme: &Theme, _status| button::Style {
                background: None,
                text_color: theme.palette().text,
                ..button::Style::default()
            })
            .on_press(Message::TrackToggleFolder {
                track_name: track.name.clone(),
            })
            .into()
        } else {
            Space::new().width(Length::Fixed(0.0)).into()
        };

        let indent = 0.0;

        let header_body = mouse_area(
            container(
                row![
                    text(Self::trim_with_ellipsis(
                        &track.name,
                        max_name_chars as usize
                    ))
                    .size(13),
                    Space::new().width(Length::Fill),
                    title_badges,
                ]
                .align_y(Alignment::Center)
                .spacing(4),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([2, 6])
            .style(move |_theme| container::Style {
                background: None,
                text_color: Some(Color::from_rgb(0.92, 0.95, 1.0)),
                ..container::Style::default()
            }),
        )
        .on_enter(Message::ShortcutsHint(Some("Select track".to_string())))
        .on_exit(Message::ShortcutsHint(None));

        let header = container(
            row![folder_toggle, header_body]
                .align_y(Alignment::Center)
                .spacing(4),
        )
        .height(Length::Fixed(TRACK_FOLDER_HEADER_HEIGHT))
        .padding([0, 6])
        .style(move |_theme| container::Style {
            background: Some(Background::Color(header_bg)),
            border: Border {
                color: Color::from_rgba(0.78, 0.87, 0.99, if selected { 0.5 } else { 0.16 }),
                width: 1.0,
                radius: 7.0.into(),
            },
            text_color: Some(Color::from_rgb(0.92, 0.95, 1.0)),
            ..container::Style::default()
        });

        let track_name = track.name.clone();
        let mut controls: Vec<Element<'static, Message>> = vec![];
        if !track.is_master && !track.is_folder {
            controls.push(
                button(
                    container(text("R").size(13))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(22.0))
                .height(Length::Fixed(22.0))
                .padding(0)
                .style(move |theme, _state| style::arm::style(theme, track.armed))
                .on_press(view_api::track_toggle_arm(track_name.clone()))
                .into(),
            );
        }
        controls.push(
            button(
                container(text("M").size(13))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0))
            .padding(0)
            .style(move |theme, _state| style::mute::style(theme, track.muted))
            .on_press(view_api::track_toggle_mute(track.name.clone()))
            .into(),
        );
        controls.push(
            button(
                container(text("S").size(13))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill),
            )
            .width(Length::Fixed(22.0))
            .height(Length::Fixed(22.0))
            .padding(0)
            .style(move |theme, _state| {
                style::solo::style(theme, track.effective_soloed, track.solo_upstream)
            })
            .on_press(view_api::track_toggle_solo(track.name.clone()))
            .into(),
        );
        if !track.is_master && !track.is_folder {
            controls.push(
                button(
                    container(text("Ø").size(13))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(22.0))
                .height(Length::Fixed(22.0))
                .padding(0)
                .style(move |theme, _state| style::phase_invert::style(theme, track.phase_inverted))
                .on_press(view_api::track_toggle_phase(track.name.clone()))
                .into(),
            );
        }
        if !track.is_master && !track.is_folder {
            controls.push(
                button(
                    container(settings().size(13))
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .center_x(Length::Fill)
                        .center_y(Length::Fill),
                )
                .width(Length::Fixed(22.0))
                .height(Length::Fixed(22.0))
                .padding(0)
                .style(move |theme, _status| style::setup::style(theme, track.setup_open))
                .on_press(Message::TrackSetupToggle(track.name.clone()))
                .into(),
            );
        }
        let controls = Row::with_children(controls)
            .spacing(4)
            .align_y(Alignment::Center);

        let (vol_min, vol_max) = TrackAutomationTarget::Volume.default_range();
        let track_name_for_volume = track.name.clone();
        let volume_slider = horizontal_slider(vol_min..=vol_max, track.level, move |value| {
            view_api::track_level(track_name_for_volume.clone(), value)
        })
        .width(Length::Fill)
        .height(Length::Fixed(12.0))
        .fill_from_start()
        .double_click_reset(0.0);

        let mut lane_rows: Column<'static, Message> = column![];
        for (lane_index, lane) in track.visible_automation_lanes.iter().enumerate() {
            let automation_row_h = layout.automation_lane_height(lane_index).max(12.0);
            lane_rows = lane_rows.push(
                container(automation_lane_header_control(
                    track.name.clone(),
                    track.level,
                    track.balance,
                    lane,
                    selected_modulator,
                ))
                .width(Length::Fill)
                .height(Length::Fixed(automation_row_h))
                .padding([4, 6])
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.19, 0.16, 0.11, 0.88))),
                    border: Border {
                        color: Color::from_rgba(0.62, 0.49, 0.28, 0.22),
                        width: 1.0,
                        radius: 6.0.into(),
                    },
                    text_color: Some(Color::from_rgb(0.84, 0.79, 0.69)),
                    ..container::Style::default()
                }),
            );
        }

        let buttons_container_height = 22.0 + 6.0;
        let slider_height_with_spacing = 12.0 + 4.0;
        let buttons_bottom = TRACK_FOLDER_HEADER_HEIGHT + buttons_container_height;
        let slider_bottom = buttons_bottom + slider_height_with_spacing;
        let resize_top = height - resize_handle_height;
        let show_buttons = resize_top >= buttons_bottom;
        let show_volume_slider = show_buttons && resize_top >= slider_bottom;

        let body = row![controls].spacing(8).align_y(Alignment::Start);

        let is_resize_hovered = track.resize_hovered;

        let body_element: Element<'static, Message> = if show_buttons {
            container(body)
                .height(Length::Shrink)
                .padding([3, 6])
                .style(move |_theme| container::Style {
                    background: None,
                    border: Border {
                        color: Color::from_rgba(
                            0.71,
                            0.82,
                            0.97,
                            if selected { 0.22 } else { 0.1 },
                        ),
                        width: 1.0,
                        radius: 8.0.into(),
                    },
                    text_color: Some(Color::from_rgb(0.90, 0.93, 0.98)),
                    ..container::Style::default()
                })
                .into()
        } else {
            Space::new().height(Length::Fixed(0.0)).into()
        };

        let setup_panel: Element<'static, Message> = if track.setup_open && !track.is_folder {
            let mut setup_lanes: Column<'static, Message> = column![];
            let track_name = track.name.clone();

            for lane in 0..track.audio_ins.min(if track.is_master { 0 } else { 1 }) {
                let input_monitor = track.input_monitor.get(lane).copied().unwrap_or(false);
                let disk_monitor = track.disk_monitor.get(lane).copied().unwrap_or(false);
                setup_lanes = setup_lanes.push(
                    container(
                        row![
                            button(
                                container(audio_waveform().size(13))
                                    .width(Length::Fill)
                                    .height(Length::Fill)
                                    .center_x(Length::Fill)
                                    .center_y(Length::Fill),
                            )
                            .width(Length::Fixed(22.0))
                            .height(Length::Fixed(22.0))
                            .padding(0)
                            .style(move |theme, _state| style::input::style(theme, input_monitor))
                            .on_press(view_api::track_toggle_input_monitor(track.name.clone())),
                            button(
                                container(disc().size(13))
                                    .width(Length::Fill)
                                    .height(Length::Fill)
                                    .center_x(Length::Fill)
                                    .center_y(Length::Fill),
                            )
                            .width(Length::Fixed(22.0))
                            .height(Length::Fixed(22.0))
                            .padding(0)
                            .style(move |theme, _state| style::disk::style(theme, disk_monitor))
                            .on_press(view_api::track_toggle_disk_monitor(track.name.clone())),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .height(Length::Fixed(lane_h))
                    .padding([4, 6])
                    .style(move |_theme| container::Style {
                        background: None,
                        ..container::Style::default()
                    }),
                );
            }

            for lane_index in 0..if track.is_master { 0 } else { track.midi_ins } {
                let selected_channel = MidiLaneChannelSelection::from_engine(
                    track.midi_lane_channels.get(lane_index).copied().flatten(),
                );
                let midi_input_monitor = track
                    .midi_input_monitor
                    .get(lane_index)
                    .copied()
                    .unwrap_or(false);
                let midi_disk_monitor = track
                    .midi_disk_monitor
                    .get(lane_index)
                    .copied()
                    .unwrap_or(false);
                setup_lanes = setup_lanes.push(
                    container(
                        row![
                            button(
                                container(audio_waveform().size(13))
                                    .width(Length::Fill)
                                    .height(Length::Fill)
                                    .center_x(Length::Fill)
                                    .center_y(Length::Fill),
                            )
                            .width(Length::Fixed(22.0))
                            .height(Length::Fixed(22.0))
                            .padding(0)
                            .style(move |theme, _state| style::input::style(
                                theme,
                                midi_input_monitor
                            ))
                            .on_press(
                                view_api::track_toggle_midi_input_monitor(track.name.clone())
                            ),
                            button(
                                container(disc().size(13))
                                    .width(Length::Fill)
                                    .height(Length::Fill)
                                    .center_x(Length::Fill)
                                    .center_y(Length::Fill),
                            )
                            .width(Length::Fixed(22.0))
                            .height(Length::Fixed(22.0))
                            .padding(0)
                            .style(move |theme, _state| style::disk::style(
                                theme,
                                midi_disk_monitor
                            ))
                            .on_press(view_api::track_toggle_midi_disk_monitor(track.name.clone())),
                            Space::new().width(Length::Fill),
                            pick_list(MidiLaneChannelSelection::ALL, Some(selected_channel), {
                                let track_name = track_name.clone();
                                move |channel| Message::TrackMidiSetupChannelSelected {
                                    track_name: track_name.clone(),
                                    channel,
                                }
                            })
                            .width(Length::Shrink)
                            .placeholder("Channel"),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(6),
                    )
                    .width(Length::Fill)
                    .height(Length::Fixed(lane_h))
                    .padding([4, 6])
                    .style(move |_theme| container::Style {
                        background: Some(Background::Color(Color::from_rgba(
                            0.12, 0.16, 0.22, 0.9,
                        ))),
                        border: Border {
                            color: Color::from_rgba(0.40, 0.45, 0.55, 0.25),
                            width: 1.0,
                            radius: 6.0.into(),
                        },
                        text_color: Some(Color::from_rgb(0.90, 0.93, 0.98)),
                        ..container::Style::default()
                    }),
                );
            }

            for _ in 0..track.visible_automation_lanes.len() {
                setup_lanes = setup_lanes.push(
                    container(Space::new())
                        .width(Length::Fill)
                        .height(Length::Fixed(lane_h))
                        .style(move |_theme| container::Style {
                            background: None,
                            ..container::Style::default()
                        }),
                );
            }

            container(setup_lanes.spacing(TRACK_SUBTRACK_GAP))
                .width(Length::Fixed(160.0))
                .height(Length::Fill)
                .padding([0, 6])
                .style(move |_theme| container::Style {
                    background: Some(Background::Color(Color::from_rgba(0.08, 0.10, 0.14, 0.6))),
                    border: Border {
                        color: Color::from_rgba(0.40, 0.45, 0.55, 0.25),
                        width: 1.0,
                        radius: 6.0.into(),
                    },
                    ..container::Style::default()
                })
                .into()
        } else {
            Space::new().width(Length::Fixed(0.0)).into()
        };

        let children_overlay: Option<Element<'static, Message>> = if track.is_folder
            && track.folder_open
        {
            Some(
                container(Column::with_children(children).spacing(TRACK_SUBTRACK_GAP))
                    .width(Length::Fill)
                    .padding(maolan_widgets::iced::Padding {
                        left: 12.0,
                        ..Default::default()
                    })
                    .style(move |_theme| container::Style {
                        background: Some(Background::Color(Color::from_rgba(0.5, 0.5, 0.5, 0.25))),
                        ..container::Style::default()
                    })
                    .into(),
            )
        } else {
            None
        };

        let track_content: Element<'static, Message> = column![
            header,
            body_element,
            Space::new().height(Length::Fill),
            lane_rows.spacing(TRACK_SUBTRACK_GAP),
        ]
        .spacing(0)
        .height(Length::Fill)
        .into();

        let mut track_ui = Stack::new().push(track_content);
        if let Some(children_overlay) = children_overlay {
            track_ui = track_ui.push(pin(children_overlay).position(Point::new(0.0, height)));
        }
        let resize_handle = mouse_area(
            mouse_area(
                container("")
                    .width(Length::Fill)
                    .height(Length::Fixed(resize_handle_height))
                    .style(move |_theme| container::Style {
                        background: if is_resize_hovered {
                            Some(Background::Color(Color::from_rgba(0.51, 0.68, 0.92, 0.95)))
                        } else {
                            None
                        },
                        border: Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 2.0.into(),
                        },
                        ..container::Style::default()
                    }),
            )
            .on_enter(Message::TrackResizeHover(track.name.clone(), true))
            .on_exit(Message::TrackResizeHover(track.name.clone(), false))
            .on_press(Message::TrackResizeStart(track.name.clone())),
        )
        .on_enter(Message::ShortcutsHint(Some("Resize height".to_string())))
        .on_exit(Message::ShortcutsHint(None));

        track_ui = track_ui.push(pin(resize_handle).position(Point::new(
            0.0,
            (height - 8.0 - resize_handle_height).max(0.0),
        )));
        if show_volume_slider {
            let volume_overlay = container(volume_slider)
                .width(Length::Fill)
                .height(Length::Fixed(12.0))
                .padding([0, 6]);
            track_ui = track_ui.push(pin(volume_overlay).position(Point::new(
                0.0,
                TRACK_FOLDER_HEADER_HEIGHT + buttons_container_height + 4.0,
            )));
        }
        let track_ui = track_ui.height(Length::Fill);

        let track_body_content = container(row![track_ui.width(Length::Fill), setup_panel])
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([0, 6])
            .style(move |_theme| container::Style {
                background: Some(Background::Color(outer_body_bg)),
                ..container::Style::default()
            });

        let track_body_border = container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_theme| container::Style {
                background: None,
                border: Border {
                    color: if track.drop_into {
                        Color::from_rgba(1.0, 0.92, 0.18, 0.98)
                    } else {
                        Color::BLACK
                    },
                    width: if track.drop_into { 4.0 } else { 1.0 },
                    radius: 8.0.into(),
                },
                ..container::Style::default()
            });

        let track_body: Element<'static, Message> = row![
            Space::new().width(Length::Fixed(indent)),
            Stack::new()
                .push(track_body_content)
                .push(track_body_border)
                .width(Length::Fill)
                .height(Length::Fixed(visible_height))
        ]
        .width(Length::Fill)
        .height(Length::Fixed(visible_height))
        .into();

        let track_with_drop = droppable(track_body)
            // Select through the drag widget so the title does not consume
            // the mouse press before the drag gesture can start.
            .on_click(Message::SelectTrack(track.name.clone()))
            .on_drag(move |position, _| Message::TrackDrag { index, position })
            .on_cancel(Message::TrackDragCanceled)
            .on_drop(Message::TrackDropped);

        let track_name_for_menu = track.name.clone();
        let track_name_for_hover = track_name_for_menu.clone();
        let track_name_for_toggle = track_name_for_menu.clone();
        let track_area = mouse_area(super::drag_preview::DragPreview::new(
            track_with_drop,
            track.name.clone(),
            outer_body_bg,
            track.dragging,
        ))
        .on_move(move |position| Message::TrackContextMenuHover {
            track_name: track_name_for_hover.clone(),
            position,
        })
        .on_right_press(Message::TrackContextMenuToggle(track_name_for_toggle));
        // Both children stay present, even with a zero-height gap, so moving
        // the preview never replaces a row's active drag widget.
        container(column![track_drop_gap(track.drop_before), track_area])
            .id(track.name)
            .width(Length::Fill)
            .into()
    }

    fn with_live_meter(
        content: Element<'static, Message>,
        track: &TrackViewData,
    ) -> Element<'static, Message> {
        let Some(levels) = track.meter_out_db.as_deref() else {
            return content;
        };
        let meter_height = meter_total_height(track.audio_outs.max(1));
        let meter_top = TRACK_FOLDER_HEADER_HEIGHT + (22.0 + 6.0) + (12.0 + 4.0) + 4.0;
        let setup_width = if track.setup_open && !track.is_folder {
            160.0
        } else {
            0.0
        };
        let meter = container(horizontal_meter(track.audio_outs, levels))
            .width(Length::Fill)
            .height(Length::Fixed(meter_height))
            .padding([0, 6]);
        let overlay = container(
            row![meter, Space::new().width(Length::Fixed(setup_width))]
                .height(Length::Fixed(meter_height)),
        )
        .width(Length::Fill)
        .height(Length::Fixed(meter_height))
        .padding([0, 6]);
        let drop_offset = if track.drop_before { 20.0 } else { 0.0 };
        Stack::new()
            .push(content)
            .push(pin(overlay).position(Point::new(0.0, meter_top + drop_offset)))
            .into()
    }

    fn render_node(
        node: &TrackNode,
        track_width_px: f32,
        selected_modulator: Option<&crate::state::Modulator>,
        force_direct: bool,
    ) -> Element<'static, Message> {
        let child_elements: Vec<Element<'static, Message>> = node
            .children
            .iter()
            .map(|child| Self::render_node(child, track_width_px, selected_modulator, true))
            .collect();

        let content = if node.children.is_empty() && !force_direct {
            let hash = Self::track_row_render_hash(
                &node.data,
                track_width_px,
                node.index,
                selected_modulator,
            );
            let track = node.data.clone();
            let index = node.index;
            let selected_modulator_arc = Arc::new(selected_modulator.cloned());
            lazy(hash, move |_| {
                Self::render_track_row(
                    track.clone(),
                    track_width_px,
                    index,
                    selected_modulator_arc.as_ref().as_ref(),
                    Vec::new(),
                )
            })
            .into()
        } else {
            Self::render_track_row(
                node.data.clone(),
                track_width_px,
                node.index,
                selected_modulator,
                child_elements,
            )
        };
        Self::with_live_meter(content, &node.data)
    }

    fn apply_drop_preview(
        node: &mut TrackNode,
        preview: Option<&crate::state::TrackDropPreview>,
    ) -> f32 {
        use crate::state::TrackDropPreview;
        node.data.drop_before =
            matches!(preview, Some(TrackDropPreview::Before(name)) if *name == node.data.name);
        node.data.drop_into =
            matches!(preview, Some(TrackDropPreview::IntoFolder(name)) if *name == node.data.name);
        let mut extra = 0.0;
        if node.data.folder_open {
            for child in &mut node.children {
                extra += Self::apply_drop_preview(child, preview);
            }
        }
        node.data.visible_height += extra;
        extra + if node.data.drop_before { 20.0 } else { 0.0 }
    }

    fn build_track_tree(entries: &[(usize, TrackViewData)]) -> Vec<TrackNode> {
        let mut children_by_parent: std::collections::HashMap<String, Vec<usize>> =
            std::collections::HashMap::new();
        for (i, (_, data)) in entries.iter().enumerate() {
            if let Some(parent) = data.parent_track.as_deref() {
                children_by_parent
                    .entry(parent.to_string())
                    .or_default()
                    .push(i);
            }
        }

        let mut roots = Vec::new();
        for (i, (_, data)) in entries.iter().enumerate() {
            if data.parent_track.is_none() {
                roots.push(Self::build_subtree(entries, i, &children_by_parent));
            }
        }
        roots
    }

    fn build_subtree(
        entries: &[(usize, TrackViewData)],
        index: usize,
        children_by_parent: &std::collections::HashMap<String, Vec<usize>>,
    ) -> TrackNode {
        let (orig_index, data) = entries[index].clone();
        let mut children = Vec::new();
        if let Some(child_indices) = children_by_parent.get(&data.name) {
            for &child_index in child_indices {
                children.push(Self::build_subtree(
                    entries,
                    child_index,
                    children_by_parent,
                ));
            }
        }
        TrackNode {
            index: orig_index,
            data,
            children,
        }
    }

    fn track_filter_matches(filter: &str, name: &str) -> bool {
        let filter = filter.trim();
        if filter.is_empty() {
            return true;
        }
        let pattern = format!("(?i).*{filter}.*");
        regex::Regex::new(&pattern).map_or_else(
            |_| name.to_lowercase().contains(&filter.to_lowercase()),
            |regex| regex.is_match(name),
        )
    }

    fn filter_track_tree(nodes: Vec<TrackNode>, filter: &str) -> Vec<TrackNode> {
        if filter.trim().is_empty() {
            return nodes;
        }

        nodes
            .into_iter()
            .filter_map(|mut node| {
                node.children = Self::filter_track_tree(node.children, filter);
                (Self::track_filter_matches(filter, &node.data.name) || !node.children.is_empty())
                    .then_some(node)
            })
            .collect()
    }

    pub fn view(
        &self,
        visible_window: VisibleTrackWindow,
        selected_modulator: Option<&crate::state::Modulator>,
        filter: &str,
    ) -> Element<'_, Message> {
        let (entries, width, drop_preview) = {
            let state = self.state.read().expect("state lock poisoned");
            let hovered_resize_track = state.hovered_track_resize_handle.as_deref();
            let soloed_track_names: std::collections::HashSet<String> = state
                .tracks
                .iter()
                .filter(|t| t.soloed)
                .map(|t| t.name.clone())
                .collect();
            let mut upstream_track_names = std::collections::HashSet::new();
            if !soloed_track_names.is_empty() {
                let mut to_process: Vec<String> = soloed_track_names.iter().cloned().collect();
                let mut processed = std::collections::HashSet::new();
                while let Some(target_name) = to_process.pop() {
                    if !processed.insert(target_name.clone()) {
                        continue;
                    }

                    for conn in &state.connections {
                        if conn.kind == crate::state::Kind::Audio
                            && conn.to_track == target_name
                            && !soloed_track_names.contains(&conn.from_track)
                        {
                            upstream_track_names.insert(conn.from_track.clone());
                            to_process.push(conn.from_track.clone());
                        }
                    }

                    for track in &state.tracks {
                        if track.parent_track.as_deref() == Some(target_name.as_str())
                            && !soloed_track_names.contains(&track.name)
                        {
                            upstream_track_names.insert(track.name.clone());
                            to_process.push(track.name.clone());
                        }
                    }
                }
            }
            let entries = state
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, track)| {
                    track.name != METRONOME_TRACK_ID
                        && !track.is_inside_closed_folder(&state.tracks)
                })
                .map(|(index, track)| {
                    (
                        index,
                        TrackViewData {
                            name: track.name.clone(),
                            drop_before: false,
                            drop_into: false,
                            dragging: state.dragging_track.as_deref() == Some(track.name.as_str()),
                            height: track.height,
                            layout: track.lane_layout(),
                            selected: state.selected.contains(track.name.as_str()),
                            resize_hovered: hovered_resize_track == Some(track.name.as_str()),
                            armed: track.armed,
                            frozen: track.frozen,
                            muted: track.muted,
                            phase_inverted: track.phase_inverted,
                            soloed: track.soloed,
                            solo_upstream: upstream_track_names.contains(&track.name),
                            is_master: track.is_master,
                            input_monitor: track.input_monitor.clone(),
                            disk_monitor: track.disk_monitor.clone(),
                            midi_input_monitor: track.midi_input_monitor.clone(),
                            midi_disk_monitor: track.midi_disk_monitor.clone(),
                            audio_ins: track.audio.ins,
                            audio_outs: track.audio.outs,
                            primary_audio_ins: track.primary_audio_ins(),
                            primary_audio_outs: track.primary_audio_outs(),
                            midi_ins: track.midi.ins,
                            midi_outs: track.midi.outs,
                            setup_open: track.setup_open,
                            midi_lane_channels: track.midi_lane_channels.clone(),
                            level: track.level,
                            balance: track.balance,
                            meter_out_db: {
                                let resize_handle_height = 6.0_f32;
                                let buttons_container_height = 22.0 + 6.0;
                                let slider_height_with_spacing = 12.0 + 4.0;
                                let buttons_bottom =
                                    TRACK_FOLDER_HEADER_HEIGHT + buttons_container_height;
                                let slider_bottom = buttons_bottom + slider_height_with_spacing;
                                let resize_top = track.height - resize_handle_height;
                                let show_buttons = resize_top >= buttons_bottom;
                                let show_volume_slider =
                                    show_buttons && resize_top >= slider_bottom;
                                let audio_outs = track.audio.outs;
                                let show_meter = if audio_outs > 0 && show_volume_slider {
                                    let meter_height = meter_total_height(audio_outs);
                                    let meter_top = slider_bottom + 4.0;
                                    let meter_bottom = meter_top + meter_height;
                                    resize_top >= meter_bottom
                                } else {
                                    false
                                };
                                if show_meter {
                                    Some(track.meter_out_db.clone())
                                } else {
                                    None
                                }
                            },
                            automation_mode: track.automation_mode.to_string(),
                            visible_automation_lanes: track
                                .automation_lanes
                                .iter()
                                .filter(|lane| lane.visible)
                                .map(|lane| VisibleAutomationLane {
                                    target: lane.target.clone(),
                                    points_len: lane.points.len(),
                                })
                                .collect(),
                            midi_learn_vol: track.midi_learn_volume.is_some(),
                            midi_learn_bal: track.midi_learn_balance.is_some(),
                            midi_learn_mute: track.midi_learn_mute.is_some(),
                            midi_learn_solo: track.midi_learn_solo.is_some(),
                            midi_learn_arm: track.midi_learn_arm.is_some(),
                            midi_learn_input_monitor: track.midi_learn_input_monitor.is_some(),
                            midi_learn_disk_monitor: track.midi_learn_disk_monitor.is_some(),
                            color: track.color,
                            is_folder: track.is_folder,
                            folder_open: track.folder_open,
                            folder_depth: track.folder_depth(&state.tracks),
                            parent_track: track.parent_track.clone(),
                            visible_height: track.visible_height(&state.tracks),
                            hidden: false,
                            effective_muted: track.effective_muted(&state.tracks),
                            effective_soloed: track.effective_soloed(&state.tracks),
                        },
                    )
                })
                .collect::<Vec<_>>();
            (
                entries,
                state.tracks_width,
                state.track_drop_preview.clone(),
            )
        };
        let track_width_px = match width {
            Length::Fixed(v) => v,
            _ => 200.0,
        };

        let mut roots = Self::filter_track_tree(Self::build_track_tree(&entries), filter);
        for root in &mut roots {
            Self::apply_drop_preview(root, drop_preview.as_ref());
        }

        let root_heights: Vec<f32> = roots
            .iter()
            .map(|r| r.data.visible_height + if r.data.drop_before { 20.0 } else { 0.0 })
            .collect();
        let filtering = !filter.trim().is_empty();
        let start = if filtering {
            0
        } else {
            visible_window.start_index.min(roots.len())
        };
        let end = if filtering {
            roots.len()
        } else {
            visible_window.end_index.min(roots.len())
        };
        let top_padding = root_heights[..start].iter().sum::<f32>();
        let bottom_padding = root_heights[end..].iter().sum::<f32>();
        let visible_height = root_heights[start..end].iter().sum::<f32>();
        let drop_at_end = matches!(drop_preview, Some(crate::state::TrackDropPreview::End));
        let total_height = (TRACK_SEARCH_HEIGHT
            + top_padding
            + visible_height
            + bottom_padding
            + if drop_at_end { 20.0 } else { 0.0 })
        .max(TRACK_SEARCH_HEIGHT);

        let children_elements: Vec<Element<'_, Message>> = roots[start..end]
            .iter()
            .map(|node| Self::render_node(node, track_width_px, selected_modulator, false))
            .collect();

        let search = text_input("Search", filter)
            .on_input(Message::TracksFilterInput)
            .size(12)
            .padding([12, 6])
            .width(Length::Fill);
        let mut result = column![
            container(search)
                .width(width)
                .height(Length::Fixed(TRACK_SEARCH_HEIGHT))
                .padding([2, 6])
        ];
        if top_padding > 0.0 {
            result = result.push(Space::new().height(Length::Fixed(top_padding)));
        }
        for child in children_elements {
            result = result.push(child);
        }
        if bottom_padding > 0.0 {
            result = result.push(Space::new().height(Length::Fixed(bottom_padding)));
        }
        result = result.push(track_drop_gap(drop_at_end));
        container(result.width(width))
            .style(|_theme| crate::style::app_background())
            .width(width)
            .height(Length::Fixed(total_height))
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_drop_preview_reserves_twenty_pixels_in_nested_folder() {
        let entries = vec![
            (
                0,
                TrackViewData {
                    name: "Folder".into(),
                    is_folder: true,
                    folder_open: true,
                    visible_height: 160.0,
                    ..Default::default()
                },
            ),
            (
                1,
                TrackViewData {
                    name: "Child".into(),
                    parent_track: Some("Folder".into()),
                    visible_height: 80.0,
                    ..Default::default()
                },
            ),
        ];
        let mut roots = Tracks::build_track_tree(&entries);
        let preview = crate::state::TrackDropPreview::Before("Child".into());
        assert_eq!(
            Tracks::apply_drop_preview(&mut roots[0], Some(&preview)),
            20.0
        );
        assert_eq!(roots[0].data.visible_height, 180.0);
        assert!(roots[0].children[0].data.drop_before);
        assert_eq!(roots[0].children[0].data.visible_height, 80.0);
    }

    #[test]
    fn meter_levels_do_not_invalidate_static_track_row() {
        let first = TrackViewData {
            meter_out_db: Some(vec![-12.0, -18.0]),
            ..TrackViewData::default()
        };
        let second = TrackViewData {
            meter_out_db: Some(vec![-1.0, -42.0]),
            ..TrackViewData::default()
        };

        assert_eq!(
            Tracks::track_row_render_hash(&first, 200.0, 0, None),
            Tracks::track_row_render_hash(&second, 200.0, 0, None)
        );
    }

    #[test]
    fn build_track_tree_groups_folder_children() {
        let entries: Vec<(usize, TrackViewData)> = vec![
            (
                0,
                TrackViewData {
                    name: "sdfv".to_string(),
                    folder_depth: 0,
                    is_folder: false,
                    ..TrackViewData::default()
                },
            ),
            (
                1,
                TrackViewData {
                    name: "folder".to_string(),
                    folder_depth: 0,
                    is_folder: true,
                    ..TrackViewData::default()
                },
            ),
            (
                2,
                TrackViewData {
                    name: "child".to_string(),
                    folder_depth: 1,
                    parent_track: Some("folder".to_string()),
                    is_folder: false,
                    ..TrackViewData::default()
                },
            ),
        ];
        let roots = Tracks::build_track_tree(&entries);
        assert_eq!(roots.len(), 2);
        assert!(roots[0].children.is_empty());
        assert_eq!(roots[1].data.name, "folder");
        assert_eq!(roots[1].children.len(), 1);
        assert_eq!(roots[1].children[0].data.name, "child");
    }

    #[test]
    fn build_track_tree_handles_child_before_parent() {
        let entries: Vec<(usize, TrackViewData)> = vec![
            (
                0,
                TrackViewData {
                    name: "child".to_string(),
                    folder_depth: 1,
                    parent_track: Some("folder".to_string()),
                    is_folder: false,
                    ..TrackViewData::default()
                },
            ),
            (
                1,
                TrackViewData {
                    name: "folder".to_string(),
                    folder_depth: 0,
                    is_folder: true,
                    ..TrackViewData::default()
                },
            ),
        ];
        let roots = Tracks::build_track_tree(&entries);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].data.name, "folder");
        assert_eq!(roots[0].children.len(), 1);
        assert_eq!(roots[0].children[0].data.name, "child");
    }

    #[test]
    fn track_filter_matches_case_insensitive_regex() {
        assert!(Tracks::track_filter_matches("bass", "Deep Bass"));
        assert!(Tracks::track_filter_matches("b.ss", "Bass"));
        assert!(!Tracks::track_filter_matches("kick", "Deep Bass"));
    }

    #[test]
    fn track_filter_falls_back_to_case_insensitive_substring_for_invalid_regex() {
        assert!(Tracks::track_filter_matches("[bass", "Lead [Bass"));
        assert!(!Tracks::track_filter_matches("[bass", "Lead Synth"));
    }

    #[test]
    fn filter_track_tree_keeps_parent_for_matching_child() {
        let roots = vec![TrackNode {
            index: 0,
            data: TrackViewData {
                name: "Folder".to_string(),
                folder_depth: 0,
                is_folder: true,
                ..TrackViewData::default()
            },
            children: vec![TrackNode {
                index: 1,
                data: TrackViewData {
                    name: "Kick".to_string(),
                    folder_depth: 1,
                    parent_track: Some("Folder".to_string()),
                    ..TrackViewData::default()
                },
                children: Vec::new(),
            }],
        }];

        let filtered = Tracks::filter_track_tree(roots, "kick");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].data.name, "Folder");
        assert_eq!(filtered[0].children.len(), 1);
        assert_eq!(filtered[0].children[0].data.name, "Kick");
    }
}
