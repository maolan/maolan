use super::*;

impl Graph {
    pub fn new_with_focus(
        state: State,
        focus: Option<String>,
        selected_modulator: Option<Modulator>,
    ) -> Self {
        Self {
            state,
            focus,
            selected_modulator,
        }
    }

    pub(super) fn effective_folder(&self, data: &StateData) -> Option<String> {
        if let Some(name) = self.focus.as_ref() {
            Some(name.clone())
        } else {
            data.connections_folder.clone()
        }
    }

    pub(super) fn effective_track_root(&self, data: &StateData) -> Option<String> {
        if let Some(name) = data.plugin_graph_track.as_ref() {
            Some(name.clone())
        } else if let Some(name) = self.focus.as_ref() {
            Some(name.clone())
        } else {
            data.connections_folder.clone()
        }
    }

    pub(super) fn get_port_kind(&self, data: &StateData, hovering_port: &Hovering) -> Option<Kind> {
        match hovering_port {
            Hovering::Port {
                track_idx,
                port_idx,
                is_input,
            } => {
                if track_idx == HW_IN_ID || track_idx == HW_OUT_ID {
                    if let Some(folder) = self.folder_track(data) {
                        let is_input = track_idx == HW_IN_ID;
                        Some(Self::track_port_kind(folder, *port_idx, is_input))
                    } else {
                        Some(Kind::Audio)
                    }
                } else if Self::is_iodelay_node(track_idx) {
                    Some(Kind::Audio)
                } else if track_idx.starts_with(MIDI_HW_IN_ID)
                    || track_idx.starts_with(MIDI_HW_OUT_ID)
                {
                    Some(Kind::MIDI)
                } else {
                    data.tracks
                        .iter()
                        .find(|t| t.name == *track_idx)
                        .map(|t| Self::track_port_kind(t, *port_idx, *is_input))
                }
            }
            _ => None,
        }
    }

    pub(super) fn track_port_kind(
        track: &crate::state::Track,
        flat_port: usize,
        is_input: bool,
    ) -> Kind {
        if is_input {
            let primary_audio = track.primary_audio_ins();
            if flat_port < primary_audio {
                Kind::Audio
            } else if flat_port < primary_audio + track.midi.ins {
                Kind::MIDI
            } else {
                Kind::Audio
            }
        } else {
            let primary_audio = track.primary_audio_outs();
            if flat_port < primary_audio {
                Kind::Audio
            } else if flat_port < primary_audio + track.midi.outs {
                Kind::MIDI
            } else {
                Kind::Audio
            }
        }
    }

    pub(super) fn connection_port_index(
        track: &crate::state::Track,
        kind: Kind,
        port: usize,
        is_input: bool,
    ) -> usize {
        if kind == Kind::MIDI {
            port + if is_input {
                track.primary_audio_ins()
            } else {
                track.primary_audio_outs()
            }
        } else if is_input {
            if port < track.primary_audio_ins() {
                port
            } else {
                track.primary_audio_ins() + track.midi.ins + (port - track.primary_audio_ins())
            }
        } else if port < track.primary_audio_outs() {
            port
        } else {
            track.primary_audio_outs() + track.midi.outs + (port - track.primary_audio_outs())
        }
    }

    pub(super) fn midi_device_label(data: &StateData, path: &str) -> String {
        data.midi_hw_labels
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_string())
    }

    pub(super) fn midi_box_width(label: &str) -> f32 {
        let width = label.chars().count() as f32 * 7.2 + 13.0;
        width.clamp(90.0, 360.0)
    }

    pub(super) fn trim_label_to_width(label: &str, width_px: f32) -> String {
        let max_chars = ((width_px - 10.0) / 7.2).floor() as i32;
        if max_chars <= 0 {
            return String::new();
        }
        label.chars().take(max_chars as usize).collect()
    }

    pub(super) const TRACK_NODE_WIDTH: f32 = 140.0;
    pub(super) const TRACK_NODE_HEIGHT: f32 = 70.0;
    // Separate canvas boxes for the generator output and measurement input.
    pub(super) const IO_DELAY_W: f32 = 200.0;
    pub(super) const IO_DELAY_H: f32 = 200.0;

    pub(super) fn track_box_size(track: &crate::state::Track) -> maolan_widgets::iced::Size {
        let input_ports = track.audio.ins + track.midi.ins;
        let output_ports = track.audio.outs + track.midi.outs;
        let max_ports = input_ports.max(output_ports);
        let height = Self::TRACK_NODE_HEIGHT.max(PluginGraph::required_height_for_ports(
            max_ports,
            AUDIO_PORT_RADIUS,
        ));
        maolan_widgets::iced::Size::new(Self::TRACK_NODE_WIDTH, height)
    }

    pub(super) fn plugin_box_size(plugin: &PluginGraphPlugin) -> maolan_widgets::iced::Size {
        maolan_widgets::iced::Size::new(PLUGIN_W, PluginGraph::plugin_height(plugin))
    }

    pub(super) fn plugin_node_position(
        data: &StateData,
        plugin: &PluginGraphPlugin,
        idx: usize,
        bounds: Rectangle,
    ) -> Point {
        let track_name = data.plugin_graph_track.clone().unwrap_or_default();
        data.plugin_graph_plugin_positions
            .get(&track_name)
            .and_then(|positions| positions.get(&plugin.instance_id))
            .copied()
            .unwrap_or_else(|| {
                let plugin_h = PluginGraph::plugin_height(plugin);
                let start_x = TRACK_IO_MARGIN_X + TRACK_IO_W + 200.0;
                let max_x = (bounds.width - PLUGIN_W - 20.0).max(start_x);
                let x = (start_x + (idx % 4) as f32 * (PLUGIN_W + 24.0)).min(max_x);
                let y = 80.0 + (idx / 4) as f32 * (plugin_h + 40.0);
                Point::new(x, y)
            })
    }

    pub(super) fn plugin_port_position(
        plugin: &PluginGraphPlugin,
        pos: Point,
        port_idx: usize,
        is_input: bool,
    ) -> Option<Point> {
        let size = Self::plugin_box_size(plugin);
        let kind = Self::plugin_port_kind(plugin, port_idx, is_input);
        let py = if is_input {
            PluginGraph::plugin_input_port_y(plugin, size.height, pos.y, kind, port_idx)
        } else {
            PluginGraph::plugin_output_port_y(plugin, size.height, pos.y, kind, port_idx)
        };
        py.map(|y| {
            let x = if kind == Kind::Audio {
                if is_input {
                    PluginGraph::plugin_input_port_x(plugin, pos.x, port_idx)
                } else {
                    PluginGraph::plugin_output_port_x(plugin, pos.x, port_idx)
                }
            } else if is_input {
                pos.x
            } else {
                pos.x + size.width
            };
            Point::new(x, y)
        })
    }

    pub(super) fn plugin_port_kind(
        plugin: &PluginGraphPlugin,
        flat_port: usize,
        is_input: bool,
    ) -> Kind {
        if is_input {
            if flat_port < plugin.audio_inputs {
                Kind::Audio
            } else {
                Kind::MIDI
            }
        } else if flat_port < plugin.audio_outputs {
            Kind::Audio
        } else {
            Kind::MIDI
        }
    }

    pub(super) fn plugin_port_color(
        plugin: &PluginGraphPlugin,
        port_idx: usize,
        is_input: bool,
    ) -> Color {
        match Self::plugin_port_kind(plugin, port_idx, is_input) {
            Kind::MIDI => midi_port_color(),
            Kind::Audio => {
                if is_input {
                    PluginGraph::plugin_input_port_color(plugin, port_idx)
                } else {
                    PluginGraph::plugin_output_port_color(plugin, port_idx)
                }
            }
        }
    }

    pub(super) fn controller_menu_params<'a>(
        data: &'a StateData,
        track_name: &str,
        instance_id: usize,
    ) -> Option<&'a Vec<PluginParameterInfo>> {
        data.plugin_parameters_by_track
            .get(track_name)
            .and_then(|cache| cache.get(&instance_id))
    }

    pub(super) fn controller_menu_rect(
        menu: &PluginControllerMenuState,
        param_count: usize,
        bounds: Rectangle,
    ) -> Rectangle {
        let item_count = param_count.max(1);
        let height = item_count as f32 * CONTROLLER_MENU_ITEM_HEIGHT;
        let x = menu
            .anchor
            .x
            .clamp(4.0, (bounds.width - CONTROLLER_MENU_WIDTH - 4.0).max(4.0));
        let y = menu
            .anchor
            .y
            .clamp(4.0, (bounds.height - height - 4.0).max(4.0));
        Rectangle::new(
            Point::new(x, y),
            maolan_widgets::iced::Size::new(CONTROLLER_MENU_WIDTH, height),
        )
    }

    pub(super) fn controller_menu_item_index(
        menu: &PluginControllerMenuState,
        param_count: usize,
        cursor: Point,
        bounds: Rectangle,
    ) -> Option<usize> {
        let rect = Self::controller_menu_rect(menu, param_count, bounds);
        if !rect.contains(cursor) {
            return None;
        }
        let rel_y = cursor.y - rect.y;
        let idx = (rel_y / CONTROLLER_MENU_ITEM_HEIGHT) as usize;
        if idx < param_count { Some(idx) } else { None }
    }

    pub(super) fn controller_range(
        param: Option<&PluginParameterInfo>,
        controller: &ShownPluginController,
    ) -> (f32, f32) {
        param
            .map(|p| (p.min as f32, p.max as f32))
            .filter(|(min, max)| min < max)
            .unwrap_or(if controller.min < controller.max {
                (controller.min, controller.max)
            } else {
                (0.0, 1.0)
            })
    }

    pub(super) fn set_controller_value_message(
        plugin: &PluginGraphPlugin,
        track_name: &str,
        param_id: u32,
        value: f32,
    ) -> Option<Message> {
        let instance_id = plugin.instance_id;
        match &plugin.node {
            #[cfg(unix)]
            PluginGraphNode::Lv2PluginInstance(_) => {
                Some(Message::Request(EngineAction::TrackSetLv2ControlValue {
                    track_name: track_name.to_string(),
                    instance_id,
                    index: param_id,
                    value,
                }))
            }
            PluginGraphNode::ClapPluginInstance(_) => {
                Some(Message::Request(EngineAction::TrackSetClapParameter {
                    track_name: track_name.to_string(),
                    instance_id,
                    param_id,
                    value: value as f64,
                }))
            }
            PluginGraphNode::Vst3PluginInstance(_) => {
                Some(Message::Request(EngineAction::TrackSetVst3Parameter {
                    track_name: track_name.to_string(),
                    instance_id,
                    param_id,
                    value,
                }))
            }
            #[cfg(target_os = "macos")]
            PluginGraphNode::AuPluginInstance(_) => {
                Some(Message::Request(EngineAction::TrackSetAuParameter {
                    track_name: track_name.to_string(),
                    instance_id,
                    param_index: param_id,
                    value,
                }))
            }
            _ => None,
        }
    }

    pub(super) fn visible_controller_rects<'a>(
        data: &'a StateData,
        track_name: &str,
        plugin: &'a PluginGraphPlugin,
        pos: Point,
    ) -> Vec<VisibleController<'a>> {
        let mut result = Vec::new();
        let Some(controller_map) = data.plugin_graph_visible_controllers.get(track_name) else {
            return result;
        };
        let Some(controllers) = controller_map.get(&plugin.instance_id) else {
            return result;
        };
        let params = Self::controller_menu_params(data, track_name, plugin.instance_id);
        let bar_w = PLUGIN_W;
        let gap = 4.0;
        let start_y = pos.y + Self::plugin_box_size(plugin).height + gap;
        for (i, controller) in controllers.iter().enumerate() {
            let y = start_y + i as f32 * (CONTROLLER_BAR_HEIGHT + gap);
            let rect = Rectangle::new(
                Point::new(pos.x, y),
                maolan_widgets::iced::Size::new(bar_w, CONTROLLER_BAR_HEIGHT),
            );
            let param = params.and_then(|p| p.iter().find(|p| p.param_id == controller.param_id));
            result.push(VisibleController {
                rect,
                plugin,
                controller,
                param,
            });
        }
        result
    }

    pub(super) fn controller_at<'a>(
        &self,
        data: &'a StateData,
        track_name: &str,
        cursor: Point,
        bounds: Rectangle,
    ) -> Option<VisibleController<'a>> {
        self.effective_folder(data)?;
        for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate().rev() {
            let pos = Self::plugin_node_position(data, plugin, idx, bounds);
            for hit in Self::visible_controller_rects(data, track_name, plugin, pos) {
                if hit.rect.contains(cursor) {
                    return Some(hit);
                }
            }
        }
        None
    }

    pub(super) fn plugin_parameter_target(
        plugin: &PluginGraphPlugin,
        param_id: u32,
        min: f32,
        max: f32,
    ) -> Option<TrackAutomationTarget> {
        let instance_id = plugin.instance_id;
        match &plugin.node {
            #[cfg(unix)]
            PluginGraphNode::Lv2PluginInstance(_) => Some(TrackAutomationTarget::Lv2Parameter {
                instance_id,
                index: param_id,
                min,
                max,
            }),
            PluginGraphNode::ClapPluginInstance(_) => Some(TrackAutomationTarget::ClapParameter {
                instance_id,
                param_id,
                min: min as f64,
                max: max as f64,
            }),
            PluginGraphNode::Vst3PluginInstance(_) => Some(TrackAutomationTarget::Vst3Parameter {
                instance_id,
                param_id,
            }),
            #[cfg(target_os = "macos")]
            PluginGraphNode::AuPluginInstance(_) => Some(TrackAutomationTarget::AuParameter {
                instance_id,
                param_index: param_id,
            }),
            _ => None,
        }
    }

    pub(super) fn controller_bar_target_at(
        &self,
        data: &StateData,
        track_name: &str,
        cursor: Point,
        bounds: Rectangle,
    ) -> Option<ModulatorTarget> {
        let hit = self.controller_at(data, track_name, cursor, bounds)?;
        let (min, max) = Self::controller_range(hit.param, hit.controller);
        let target = Self::plugin_parameter_target(hit.plugin, hit.controller.param_id, min, max)?;
        Some(ModulatorTarget {
            track_name: track_name.to_string(),
            target,
            min,
            max,
        })
    }

    pub(super) fn is_controller_assigned(
        &self,
        track_name: &str,
        plugin: &PluginGraphPlugin,
        controller: &ShownPluginController,
        min: f32,
        max: f32,
    ) -> bool {
        let Some(m) = self.selected_modulator.as_ref() else {
            return false;
        };
        let Some(target) = Self::plugin_parameter_target(plugin, controller.param_id, min, max)
        else {
            return false;
        };
        m.targets
            .iter()
            .any(|t| t.matches_target(track_name, &target))
    }

    pub(super) fn is_hw_node(name: &str) -> bool {
        name == HW_IN_ID
            || name == HW_OUT_ID
            || name.starts_with(MIDI_HW_IN_ID)
            || name.starts_with(MIDI_HW_OUT_ID)
    }

    pub(super) fn is_track_view_hw_node(name: &str) -> bool {
        name == HW_IN_ID || name == HW_OUT_ID
    }

    pub(super) fn is_iodelay_node(name: &str) -> bool {
        name == IO_DELAY_ID || Self::iodelay_measurement_id(name).is_some()
    }

    pub(super) fn iodelay_measurement_id(endpoint: &str) -> Option<u64> {
        if endpoint == IO_DELAY_ID {
            Some(0)
        } else {
            endpoint.strip_prefix("iodelay:measurement:")?.parse().ok()
        }
    }

    pub(super) fn iodelay_measurement_endpoint(id: u64) -> String {
        if id == 0 {
            IO_DELAY_ID.to_string()
        } else {
            format!("{IO_DELAY_ID}:measurement:{id}")
        }
    }

    pub(super) fn iodelay_measurement_ids(data: &StateData) -> Vec<u64> {
        let ids = data.iodelay_section["measurements"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|measurement| measurement["id"].as_u64())
            .collect::<Vec<_>>();
        if !ids.is_empty() {
            return ids;
        }
        if data.iodelay_section["measurement_added"]
            .as_bool()
            .unwrap_or(false)
            || data.connections.iter().any(|connection| {
                connection.to_track == IO_DELAY_ID
                    || connection.to_track.starts_with("iodelay:measurement:")
            })
        {
            vec![0]
        } else {
            Vec::new()
        }
    }

    pub(super) fn iodelay_enabled(data: &StateData) -> bool {
        data.iodelay_section
            .get("enabled")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    }

    pub(super) fn iodelay_uses_ms(data: &StateData) -> bool {
        data.iodelay_section["units"].as_str() == Some("ms")
    }

    fn iodelay_format_latency(data: &StateData, frames: f64) -> String {
        if Self::iodelay_uses_ms(data) {
            format!(
                "{:.3} ms",
                frames * 1000.0 / f64::from(data.hw_sample_rate_hz.max(1))
            )
        } else {
            format!("{frames:.3} samples")
        }
    }

    pub(super) fn iodelay_readout(data: &StateData, measurement_id: u64) -> String {
        use maolan_engine::mtdm::IoDelayStatus;
        let report = data
            .iodelay_reports
            .get(&measurement_id)
            .copied()
            .or_else(|| {
                (measurement_id == 0)
                    .then_some(data.iodelay_report)
                    .flatten()
            });
        match report {
            None => "Waiting for audio".into(),
            Some(report) => match report.status {
                IoDelayStatus::BelowThreshold => "No return signal".into(),
                IoDelayStatus::Collecting => "Collecting…".into(),
                IoDelayStatus::Resolved => {
                    let input_total = report.delay_frames / 2.0;
                    let output_total = report.delay_frames - input_total;
                    let input_extra = input_total - data.iodelay_engine_input_latency_frames as f64;
                    let output_extra =
                        output_total - data.iodelay_engine_output_latency_frames as f64;
                    format!(
                        "In total: {}\nIn extra: {}\nOut total: {}\nOut extra: {}{}",
                        Self::iodelay_format_latency(data, input_total),
                        Self::iodelay_format_latency(data, input_extra),
                        Self::iodelay_format_latency(data, output_total),
                        Self::iodelay_format_latency(data, output_extra),
                        if report.inverted { " (inverted)" } else { "" },
                    )
                }
            },
        }
    }

    pub(super) fn iodelay_unit_rect(data: &StateData, bounds: Rectangle) -> Rectangle {
        let rect = Self::iodelay_box_rect(data, bounds, true);
        Rectangle::new(
            Point::new(rect.x + 8.0, rect.y + rect.height - 26.0),
            maolan_widgets::iced::Size::new(rect.width - 16.0, 22.0),
        )
    }

    pub(super) fn iodelay_calibrate_rect(
        data: &StateData,
        bounds: Rectangle,
        id: u64,
    ) -> Rectangle {
        let rect = Self::iodelay_measurement_box_rect(data, bounds, id);
        Rectangle::new(
            Point::new(rect.x + 8.0, rect.y + rect.height - 26.0),
            maolan_widgets::iced::Size::new(rect.width - 16.0, 22.0),
        )
    }

    pub(super) fn iodelay_can_calibrate(data: &StateData, id: u64) -> bool {
        data.iodelay_reports
            .get(&id)
            .or_else(|| (id == 0).then_some(data.iodelay_report.as_ref()).flatten())
            .is_some_and(|report| report.status == maolan_engine::mtdm::IoDelayStatus::Resolved)
    }

    pub(super) const IO_DELAY_GENERATOR_UI_ID: &str = "iodelay:generator-ui";
    const IO_DELAY_MEASUREMENT_UI_PREFIX: &str = "iodelay:measurement-ui:";

    pub(super) fn iodelay_measurement_ui_id(id: u64) -> String {
        format!("{}{id}", Self::IO_DELAY_MEASUREMENT_UI_PREFIX)
    }

    pub(super) fn iodelay_measurement_ui_measurement_id(track_idx: &str) -> Option<u64> {
        track_idx
            .strip_prefix(Self::IO_DELAY_MEASUREMENT_UI_PREFIX)?
            .parse()
            .ok()
    }

    pub(super) fn iodelay_box_rect(
        data: &StateData,
        bounds: Rectangle,
        generator: bool,
    ) -> Rectangle {
        let section = &data.iodelay_section;
        let (x, y) = if generator {
            (
                section["generator_position"]["x"].as_f64(),
                section["generator_position"]["y"].as_f64(),
            )
        } else {
            (
                section["position"]["x"].as_f64(),
                section["position"]["y"].as_f64(),
            )
        };
        if let (Some(x), Some(y)) = (x, y) {
            return Rectangle::new(
                Point::new(x as f32, y as f32),
                maolan_widgets::iced::Size::new(Self::IO_DELAY_W, Self::IO_DELAY_H),
            );
        }
        let measurement_x = (bounds.width - FOLDER_HW_WIDTH - 10.0 - Self::IO_DELAY_W).max(0.0);
        let x = if generator {
            (measurement_x - Self::IO_DELAY_W - 20.0).max(0.0)
        } else {
            measurement_x
        };
        let y = ((bounds.height - Self::IO_DELAY_H) / 2.0).max(0.0);
        Rectangle::new(
            Point::new(x, y),
            maolan_widgets::iced::Size::new(Self::IO_DELAY_W, Self::IO_DELAY_H),
        )
    }

    pub(super) fn iodelay_measurement_box_rect(
        data: &StateData,
        bounds: Rectangle,
        id: u64,
    ) -> Rectangle {
        let key = id.to_string();
        if let (Some(x), Some(y)) = (
            data.iodelay_section["measurement_positions"][&key]["x"].as_f64(),
            data.iodelay_section["measurement_positions"][&key]["y"].as_f64(),
        ) {
            return Rectangle::new(
                Point::new(x as f32, y as f32),
                maolan_widgets::iced::Size::new(Self::IO_DELAY_W, Self::IO_DELAY_H),
            );
        }
        if id == 0 {
            return Self::iodelay_box_rect(data, bounds, false);
        }
        let ids = Self::iodelay_measurement_ids(data);
        let index = ids
            .iter()
            .position(|candidate| *candidate == id)
            .unwrap_or(0);
        let rows = (((bounds.height - 40.0).max(Self::IO_DELAY_H) / (Self::IO_DELAY_H + 20.0))
            .floor() as usize)
            .max(1);
        let base = Self::iodelay_box_rect(data, bounds, false);
        let column = index / rows;
        let row = index % rows;
        Rectangle::new(
            Point::new(
                (base.x - column as f32 * (Self::IO_DELAY_W + 20.0)).max(0.0),
                20.0 + row as f32 * (Self::IO_DELAY_H + 20.0),
            ),
            maolan_widgets::iced::Size::new(Self::IO_DELAY_W, Self::IO_DELAY_H),
        )
    }

    pub(super) fn iodelay_measurement_port_pos(
        data: &StateData,
        bounds: Rectangle,
        id: u64,
    ) -> Point {
        let rect = Self::iodelay_measurement_box_rect(data, bounds, id);
        Point::new(rect.x, rect.y + rect.height / 2.0)
    }

    pub(super) fn iodelay_port_pos(data: &StateData, bounds: Rectangle, is_input: bool) -> Point {
        let rect = Self::iodelay_box_rect(data, bounds, !is_input);
        let y = rect.y + rect.height / 2.0;
        Point::new(
            if is_input {
                rect.x
            } else {
                rect.x + rect.width
            },
            y,
        )
    }
}
