use super::*;

impl Graph {
    pub(super) fn handle_left_press(
        &self,
        state: &mut GraphState,
        data: &mut StateData,
        cursor: mouse::Cursor,
        screen_cursor: Point,
        cursor_position: Point,
        bounds: Rectangle,
        zoom: f32,
    ) -> Option<Action<Message>> {
        let hw_width = 70.0;
        let midi_hw_box_h = 24.0;
        let midi_hw_box_gap = 6.0;
        // Controller context menu takes precedence when open.
        if let Some(menu) = data.plugin_graph_controller_menu.as_ref() {
            let track_name = menu.track_name.clone();
            let instance_id = menu.instance_id;
            let params = Self::controller_menu_params(data, &track_name, instance_id);
            let param_count = params.map(|p| p.len()).unwrap_or(0);
            if let Some(idx) =
                Self::controller_menu_item_index(menu, param_count, cursor_position, bounds)
                && let Some(param) = params.and_then(|p| p.get(idx))
            {
                let value = ((param.min + param.max) / 2.0) as f32;
                return Some(Action::publish(Message::PluginGraphShowController {
                    track_name,
                    instance_id,
                    param_id: param.param_id,
                    name: param.name.clone(),
                    value,
                    min: param.min as f32,
                    max: param.max as f32,
                }));
            }
            return Some(Action::publish(Message::PluginGraphControllerMenuClose));
        }

        // Show the modulator target range dialog when clicking a controller
        // while a modulator is selected; otherwise start dragging the slider.
        let controller_track_name = self.effective_track_root(data).unwrap_or_default();
        if let Some(modulator) = self.selected_modulator.as_ref() {
            if let Some(target) =
                self.controller_bar_target_at(data, &controller_track_name, cursor_position, bounds)
            {
                return Some(
                    Action::publish(Message::ModulatorTargetShow {
                        modulator_id: modulator.id,
                        track_name: target.track_name,
                        target: target.target,
                    })
                    .and_capture(),
                );
            }
        } else if let Some(hit) =
            self.controller_at(data, &controller_track_name, cursor_position, bounds)
        {
            let (min, max) = Self::controller_range(hit.param, hit.controller);
            state.controller_drag = Some(ControllerDrag {
                track_name: controller_track_name,
                instance_id: hit.plugin.instance_id,
                param_id: hit.controller.param_id,
                rect: hit.rect,
                min,
                max,
            });
            return Some(Action::capture());
        }

        let ctrl = data.ctrl;
        let mut pending_action: Option<Action<Message>> = None;

        let folder = self.folder_track(data);
        let folder_view = folder.is_some();
        if let Some(folder) = folder {
            let in_count = Self::folder_input_count(folder);
            for j in 0..in_count {
                let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::folder_input_port_position(folder, j, bounds, hw_width),
                );
                if cursor_position.distance(pos) * zoom < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: HW_IN_ID.to_string(),
                        from_port: j,
                        kind: Self::track_port_kind(folder, j, true),
                        point: cursor_position,
                        is_input: false,
                    });
                    return Some(Action::capture());
                }
            }

            let out_count = Self::folder_output_count(folder);
            for j in 0..out_count {
                let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::folder_output_port_position(folder, j, bounds, hw_width),
                );
                if cursor_position.distance(pos) * zoom < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: HW_OUT_ID.to_string(),
                        from_port: j,
                        kind: Self::track_port_kind(folder, j, false),
                        point: cursor_position,
                        is_input: true,
                    });
                    return Some(Action::capture());
                }
            }
        }

        if folder_view
            && ((screen_cursor.x < hw_width
                && self
                    .folder_track(data)
                    .is_some_and(|track| Self::folder_input_count(track) > 0))
                || (screen_cursor.x > bounds.width - hw_width
                    && self
                        .folder_track(data)
                        .is_some_and(|track| Self::folder_output_count(track) > 0)))
        {
            return Some(Action::capture());
        }

        if !folder_view && let Some(hw_in) = &data.hw_in {
            let pos = Point::new(0.0, 0.0);
            for j in 0..hw_in.channels {
                let py = pos.y
                    + 50.0
                    + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32) * (j + 1) as f32;
                if cursor_position.distance(
                    crate::connections::zoom::Viewport::new(data, bounds)
                        .world(Point::new(pos.x + hw_width, py)),
                ) * zoom
                    < 10.0
                {
                    data.connecting = Some(Connecting {
                        from_track: HW_IN_ID.to_string(),
                        from_port: j,
                        kind: Kind::Audio,
                        point: cursor_position,
                        is_input: false,
                    });
                    return Some(Action::capture());
                }
            }
            if Rectangle::new(
                pos,
                maolan_widgets::iced::Size::new(hw_width, bounds.height),
            )
            .contains(screen_cursor)
            {
                let now = Instant::now();
                if let Some((last_track, last_time)) = &data.connections_last_track_click
                    && *last_track == HW_IN_ID
                    && now.duration_since(*last_time) <= DOUBLE_CLICK
                {
                    data.connections_last_track_click = None;
                    return Some(Action::publish(if data.selected_backend.is_jack() {
                        Message::OpenJackConnections
                    } else {
                        Message::OpenHwPorts { input: true }
                    }));
                }
                data.connections_last_track_click = Some((HW_IN_ID.to_string(), now));
                return Some(Action::capture());
            }
        }

        if !folder_view && let Some(hw_out) = &data.hw_out {
            let pos = Point::new(bounds.width - hw_width, 0.0);
            for j in 0..hw_out.channels {
                let py = pos.y
                    + 50.0
                    + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32) * (j + 1) as f32;
                if cursor_position.distance(
                    crate::connections::zoom::Viewport::new(data, bounds)
                        .world(Point::new(pos.x, py)),
                ) * zoom
                    < 10.0
                {
                    data.connecting = Some(Connecting {
                        from_track: HW_OUT_ID.to_string(),
                        from_port: j,
                        kind: Kind::Audio,
                        point: cursor_position,
                        is_input: true,
                    });
                    return Some(Action::capture());
                }
            }
            if Rectangle::new(
                pos,
                maolan_widgets::iced::Size::new(hw_width, bounds.height),
            )
            .contains(screen_cursor)
            {
                let now = Instant::now();
                if let Some((last_track, last_time)) = &data.connections_last_track_click
                    && *last_track == HW_OUT_ID
                    && now.duration_since(*last_time) <= DOUBLE_CLICK
                {
                    data.connections_last_track_click = None;
                    return Some(Action::publish(if data.selected_backend.is_jack() {
                        Message::OpenJackConnections
                    } else {
                        Message::OpenHwPorts { input: false }
                    }));
                }
                data.connections_last_track_click = Some((HW_OUT_ID.to_string(), now));
                return Some(Action::capture());
            }
        }

        if !folder_view && Self::iodelay_enabled(data) {
            let out_pos = Self::iodelay_port_pos(data, bounds, false);
            if cursor_position.distance(out_pos) < 10.0 {
                data.connecting = Some(Connecting {
                    from_track: IO_DELAY_ID.to_string(),
                    from_port: 0,
                    kind: Kind::Audio,
                    point: cursor_position,
                    is_input: false,
                });
                return Some(Action::capture());
            }
            if Self::iodelay_unit_rect(data, bounds).contains(cursor_position) {
                return Some(Action::publish(Message::ToggleIoDelayUnit));
            }
            for measurement_id in Self::iodelay_measurement_ids(data) {
                let in_pos = Self::iodelay_measurement_port_pos(data, bounds, measurement_id);
                if cursor_position.distance(in_pos) < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: Self::iodelay_measurement_endpoint(measurement_id),
                        from_port: 0,
                        kind: Kind::Audio,
                        point: cursor_position,
                        is_input: true,
                    });
                    return Some(Action::capture());
                }
            }
            for id in Self::iodelay_measurement_ids(data) {
                if Self::iodelay_calibrate_rect(data, bounds, id).contains(cursor_position) {
                    return Some(if Self::iodelay_can_calibrate(data, id) {
                        Action::publish(Message::Request(EngineAction::IoDelayCalibrate {
                            measurement_id: id,
                        }))
                    } else {
                        Action::capture()
                    });
                }
            }
            let mut boxes = vec![(
                Self::IO_DELAY_GENERATOR_UI_ID.to_string(),
                Self::iodelay_box_rect(data, bounds, true),
            )];
            boxes.extend(Self::iodelay_measurement_ids(data).into_iter().map(|id| {
                (
                    Self::iodelay_measurement_ui_id(id),
                    Self::iodelay_measurement_box_rect(data, bounds, id),
                )
            }));
            for (track_idx, rect) in boxes {
                if rect.contains(cursor_position) {
                    data.moving_track = Some(MovingTrack {
                        track_idx,
                        offset_x: cursor_position.x - rect.x,
                        offset_y: cursor_position.y - rect.y,
                        start_position: Point::new(rect.x, rect.y),
                    });
                    return Some(Action::capture());
                }
            }
        }

        if !folder_view {
            for (idx, device) in data.opened_midi_in_hw.iter().enumerate() {
                let label = Self::midi_device_label(data, device);
                let default_rect =
                    Self::default_midi_in_rect(idx, &label, midi_hw_box_h, midi_hw_box_gap);
                let port_pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::midi_hw_in_port_pos(data, device, idx, midi_hw_box_h, midi_hw_box_gap),
                );
                if cursor_position.distance(port_pos) * zoom < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: format!("{MIDI_HW_IN_ID}:{device}"),
                        from_port: 0,
                        kind: Kind::MIDI,
                        point: cursor_position,
                        is_input: false,
                    });
                    return Some(Action::capture());
                }
                let pos = data
                    .midi_hw_in_positions
                    .get(device)
                    .copied()
                    .unwrap_or(Point::new(default_rect.x, default_rect.y));
                let rect = Rectangle::new(
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                );
                if rect.contains(screen_cursor) {
                    data.moving_track = Some(MovingTrack {
                        track_idx: format!("{MIDI_HW_IN_ID}:{device}"),
                        offset_x: screen_cursor.x - pos.x,
                        offset_y: screen_cursor.y - pos.y,
                        start_position: pos,
                    });
                    return Some(Action::capture());
                }
            }

            for (idx, device) in data.opened_midi_out_hw.iter().enumerate() {
                let label = Self::midi_device_label(data, device);
                let default_rect = Self::default_midi_out_rect(
                    idx,
                    &label,
                    bounds,
                    hw_width,
                    midi_hw_box_h,
                    midi_hw_box_gap,
                );
                let port_pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::midi_hw_out_port_pos(
                        data,
                        device,
                        idx,
                        bounds,
                        hw_width,
                        midi_hw_box_h,
                        midi_hw_box_gap,
                    ),
                );
                if cursor_position.distance(port_pos) * zoom < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: format!("{MIDI_HW_OUT_ID}:{device}"),
                        from_port: 0,
                        kind: Kind::MIDI,
                        point: cursor_position,
                        is_input: true,
                    });
                    return Some(Action::capture());
                }
                let pos = data
                    .midi_hw_out_positions
                    .get(device)
                    .copied()
                    .unwrap_or(Point::new(default_rect.x, default_rect.y));
                let rect = Rectangle::new(
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                );
                if rect.contains(screen_cursor) {
                    data.moving_track = Some(MovingTrack {
                        track_idx: format!("{MIDI_HW_OUT_ID}:{device}"),
                        offset_x: screen_cursor.x - pos.x,
                        offset_y: screen_cursor.y - pos.y,
                        start_position: pos,
                    });
                    return Some(Action::capture());
                }
            }
        }

        let visible_names = self.visible_track_names(data);
        for track in data.tracks.iter().rev() {
            if !visible_names.contains(&track.name) {
                continue;
            }
            let track_name = track.name.clone();
            let track_pos = track.position;
            let track_size = Self::track_box_size(track);
            let t_ins = track.primary_audio_ins() + track.midi.ins + track.return_count();
            for j in 0..t_ins {
                let port_pos = Self::track_port_position(track, j, track_pos, track_size);
                if cursor_position.distance(port_pos) < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: track_name.clone(),
                        from_port: j,
                        kind: Self::track_port_kind(track, j, true),
                        point: cursor_position,
                        is_input: true,
                    });
                    return Some(Action::capture());
                }
            }

            let t_outs = track.primary_audio_outs() + track.midi.outs + track.send_count();
            for j in 0..t_outs {
                let port_pos = Self::track_output_port_position(track, j, track_pos, track_size);
                if cursor_position.distance(port_pos) < 10.0 {
                    data.connecting = Some(Connecting {
                        from_track: track_name.clone(),
                        from_port: j,
                        kind: Self::track_port_kind(track, j, false),
                        point: cursor_position,
                        is_input: false,
                    });
                    return Some(Action::capture());
                }
            }

            if Rectangle::new(track_pos, track_size).contains(cursor_position) {
                let now = Instant::now();
                if let Some((last_track, last_time)) = &data.connections_last_track_click
                    && *last_track == track_name
                    && now.duration_since(*last_time) <= DOUBLE_CLICK
                {
                    data.connections_last_track_click = None;
                    return Some(Action::publish(Message::EditorConnectionsOpen(
                        track_name.clone(),
                    )));
                }
                data.connections_last_track_click = Some((track_name.clone(), now));

                if ctrl {
                    pending_action = Some(Action::publish(Message::ConnectionViewSelectTrack(
                        track_name.clone(),
                    )));
                } else {
                    data.moving_track = Some(MovingTrack {
                        track_idx: track_name.clone(),
                        offset_x: cursor_position.x - track_pos.x,
                        offset_y: cursor_position.y - track_pos.y,
                        start_position: track_pos,
                    });
                    let mut set = std::collections::HashSet::new();
                    set.insert(track_name.clone());
                    data.connection_view_selection = ConnectionViewSelection::Tracks(set);
                    pending_action = Some(Action::capture());
                }
                break;
            }
        }

        if folder_view {
            for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate().rev() {
                let pos = Self::plugin_node_position(data, plugin, idx, bounds);
                let total_ins = plugin.audio_inputs + plugin.midi_inputs;
                for j in 0..total_ins {
                    let Some(point) = Self::plugin_port_position(plugin, pos, j, true) else {
                        continue;
                    };
                    let radius = if Self::plugin_port_kind(plugin, j, true) == Kind::Audio {
                        PORT_HIT_RADIUS
                    } else {
                        MIDI_HIT_RADIUS
                    };
                    if cursor_position.distance(point) <= radius {
                        data.plugin_graph_connecting = Some(PluginConnecting {
                            from_node: plugin.node.clone(),
                            from_port: j,
                            kind: Self::plugin_port_kind(plugin, j, true),
                            point: cursor_position,
                            is_input: true,
                        });
                        return Some(Action::capture());
                    }
                }
                let total_outs = plugin.audio_outputs + plugin.midi_outputs;
                for j in 0..total_outs {
                    let Some(point) = Self::plugin_port_position(plugin, pos, j, false) else {
                        continue;
                    };
                    let radius = if Self::plugin_port_kind(plugin, j, false) == Kind::Audio {
                        PORT_HIT_RADIUS
                    } else {
                        MIDI_HIT_RADIUS
                    };
                    if cursor_position.distance(point) <= radius {
                        data.plugin_graph_connecting = Some(PluginConnecting {
                            from_node: plugin.node.clone(),
                            from_port: j,
                            kind: Self::plugin_port_kind(plugin, j, false),
                            point: cursor_position,
                            is_input: false,
                        });
                        return Some(Action::capture());
                    }
                }
            }

            for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate().rev() {
                let pos = Self::plugin_node_position(data, plugin, idx, bounds);
                let size = Self::plugin_box_size(plugin);
                if Rectangle::new(pos, size).contains(cursor_position) {
                    let instance_id = plugin.instance_id;
                    let node = plugin.node.clone();
                    let plugin_id = plugin.plugin_id.clone();
                    select_plugin_indices(
                        &mut data.plugin_graph_selected_plugins,
                        instance_id,
                        ctrl,
                    );
                    data.plugin_graph_selected_connections.clear();
                    data.connection_view_selection = ConnectionViewSelection::None;
                    let now = Instant::now();
                    let is_double_click = data.plugin_graph_last_plugin_click.as_ref().is_some_and(
                        |(last_id, last_time)| {
                            *last_id == instance_id
                                && now.duration_since(*last_time) <= DOUBLE_CLICK
                        },
                    );
                    if is_double_click {
                        data.plugin_graph_last_plugin_click = None;
                        let track_name = self.effective_track_root(data).unwrap_or_default();
                        let clip_idx = data
                            .plugin_graph_clip
                            .as_ref()
                            .map(|target| target.clip_idx);
                        return match &node {
                            #[cfg(unix)]
                            PluginGraphNode::Lv2PluginInstance(_) => {
                                Some(Action::publish(Message::OpenLv2PluginUi {
                                    track_name,
                                    clip_idx,
                                    instance_id,
                                }))
                            }
                            PluginGraphNode::ClapPluginInstance(_) => {
                                Some(Action::publish(Message::ShowClapPluginUi {
                                    track_name,
                                    clip_idx,
                                    instance_id,
                                    plugin_id: plugin_id.clone(),
                                }))
                            }
                            PluginGraphNode::Vst3PluginInstance(_) => {
                                Some(Action::publish(Message::OpenVst3PluginUi {
                                    track_name,
                                    clip_idx,
                                    instance_id,
                                    plugin_id: plugin_id.clone(),
                                }))
                            }
                            #[cfg(target_os = "macos")]
                            PluginGraphNode::AuPluginInstance(_) => {
                                Some(Action::publish(Message::OpenAuPluginUi {
                                    track_name,
                                    clip_idx,
                                    instance_id,
                                    plugin_id: plugin_id.clone(),
                                }))
                            }
                            PluginGraphNode::TrackInput | PluginGraphNode::TrackOutput => {
                                Some(Action::capture())
                            }
                        };
                    }
                    data.plugin_graph_last_plugin_click = Some((instance_id, now));
                    data.plugin_graph_moving_plugin = Some(MovingPlugin {
                        instance_id,
                        offset_x: cursor_position.x - pos.x,
                        offset_y: cursor_position.y - pos.y,
                        start_position: pos,
                    });
                    return Some(Action::capture());
                }
            }

            let mut clicked_plugin_connection = None;
            for (idx, conn) in data.plugin_graph_connections.iter().enumerate() {
                let start = self.plugin_graph_node_port_position(
                    data,
                    &conn.from_node,
                    conn.from_port,
                    false,
                    bounds,
                    hw_width,
                );
                let end = self.plugin_graph_node_port_position(
                    data,
                    &conn.to_node,
                    conn.to_port,
                    true,
                    bounds,
                    hw_width,
                );
                if let (Some(start), Some(end)) = (start, end) {
                    let start_edge = Self::plugin_graph_node_edge(&conn.from_node, false);
                    let end_edge = Self::plugin_graph_node_edge(&conn.to_node, true);
                    let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                    if is_cubic_bezier_hit(start, c1, c2, end, cursor_position, 100, 12.0) {
                        clicked_plugin_connection = Some(idx);
                        break;
                    }
                }
            }
            if let Some(idx) = clicked_plugin_connection {
                select_connection_indices(&mut data.plugin_graph_selected_connections, idx, ctrl);
                data.plugin_graph_selected_plugins.clear();
                data.plugin_graph_selected_connectable_connections.clear();
                return Some(Action::request_redraw());
            }

            let mut clicked_connectable_connection = None;
            for (idx, conn) in data.connectable_connections.iter().enumerate() {
                let involves_child = matches!(conn.from, ConnectableRef::ChildTrack(_))
                    || matches!(conn.to, ConnectableRef::ChildTrack(_));
                if !involves_child {
                    continue;
                }
                let start = self.connectable_port_position(
                    data,
                    &conn.from,
                    conn.from_port,
                    false,
                    conn.kind,
                    bounds,
                );
                let end = self.connectable_port_position(
                    data,
                    &conn.to,
                    conn.to_port,
                    true,
                    conn.kind,
                    bounds,
                );
                if let (Some(start), Some(end)) = (start, end) {
                    let start_edge = Self::connectable_port_edge(&conn.from, false);
                    let end_edge = Self::connectable_port_edge(&conn.to, true);
                    let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                    if is_cubic_bezier_hit(start, c1, c2, end, cursor_position, 100, 12.0) {
                        clicked_connectable_connection = Some(idx);
                        break;
                    }
                }
            }
            if let Some(idx) = clicked_connectable_connection {
                select_connection_indices(
                    &mut data.plugin_graph_selected_connectable_connections,
                    idx,
                    ctrl,
                );
                data.plugin_graph_selected_connections.clear();
                data.plugin_graph_selected_plugins.clear();
                data.connection_view_selection = ConnectionViewSelection::None;
                return Some(Action::request_redraw());
            }
        }

        let mut clicked_connection = None;
        let folder_name_opt = self.effective_folder(data);
        for (idx, conn) in data.connections.iter().enumerate() {
            // In folder view, hide track-level connections that involve the folder
            // track itself; those are managed in the root connections view.
            let from_visible = if self.effective_folder(data).is_some() {
                Self::is_track_view_hw_node(&conn.from_track)
                    || visible_names.contains(&conn.from_track)
            } else {
                Self::is_hw_node(&conn.from_track)
                    || Self::is_iodelay_node(&conn.from_track)
                    || visible_names.contains(&conn.from_track)
            };
            let to_visible = if self.effective_folder(data).is_some() {
                Self::is_track_view_hw_node(&conn.to_track)
                    || visible_names.contains(&conn.to_track)
            } else {
                Self::is_hw_node(&conn.to_track)
                    || Self::is_iodelay_node(&conn.to_track)
                    || visible_names.contains(&conn.to_track)
            };
            if !from_visible || !to_visible {
                continue;
            }
            let start_track_option = data.tracks.iter().find(|t| t.name == conn.from_track);
            let end_track_option = data.tracks.iter().find(|t| t.name == conn.to_track);

            let start_is_folder = folder_name_opt.as_deref() == Some(conn.from_track.as_str());
            let end_is_folder = folder_name_opt.as_deref() == Some(conn.to_track.as_str());

            let start_point = if conn.from_track == HW_IN_ID
                || (self.effective_folder(data).is_some() && start_is_folder)
            {
                if let Some(folder) = self.folder_track(data) {
                    Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                        Self::folder_input_port_position(folder, conn.from_port, bounds, hw_width),
                    ))
                } else {
                    data.hw_in.as_ref().map(|hw_in| {
                        let py = 50.0
                            + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32)
                                * (conn.from_port + 1) as f32;
                        crate::connections::zoom::Viewport::new(data, bounds)
                            .world(Point::new(hw_width, py))
                    })
                }
            } else if let Some(device) = conn.from_track.strip_prefix(&format!("{MIDI_HW_IN_ID}:"))
            {
                data.opened_midi_in_hw
                    .iter()
                    .position(|d| d == device)
                    .map(|idx| {
                        crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::midi_hw_in_port_pos(
                                data,
                                device,
                                idx,
                                midi_hw_box_h,
                                midi_hw_box_gap,
                            ),
                        )
                    })
            } else if conn.from_track == IO_DELAY_ID {
                Self::iodelay_enabled(data).then(|| Self::iodelay_port_pos(data, bounds, false))
            } else {
                start_track_option.map(|t| {
                    let track_size = Self::track_box_size(t);
                    let port_idx = Self::connection_port_index(t, conn.kind, conn.from_port, false);
                    Self::track_output_port_position(t, port_idx, t.position, track_size)
                })
            };

            let end_point = if conn.to_track == HW_OUT_ID
                || (self.effective_folder(data).is_some() && end_is_folder)
            {
                if let Some(folder) = self.folder_track(data) {
                    Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                        Self::folder_output_port_position(folder, conn.to_port, bounds, hw_width),
                    ))
                } else {
                    data.hw_out.as_ref().map(|hw_out| {
                        let py = 50.0
                            + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32)
                                * (conn.to_port + 1) as f32;
                        crate::connections::zoom::Viewport::new(data, bounds)
                            .world(Point::new(bounds.width - hw_width, py))
                    })
                }
            } else if let Some(device) = conn.to_track.strip_prefix(&format!("{MIDI_HW_OUT_ID}:")) {
                data.opened_midi_out_hw
                    .iter()
                    .position(|d| d == device)
                    .map(|idx| {
                        crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::midi_hw_out_port_pos(
                                data,
                                device,
                                idx,
                                bounds,
                                hw_width,
                                midi_hw_box_h,
                                midi_hw_box_gap,
                            ),
                        )
                    })
            } else if let Some(measurement_id) = Self::iodelay_measurement_id(&conn.to_track) {
                (Self::iodelay_enabled(data)
                    && Self::iodelay_measurement_ids(data).contains(&measurement_id))
                .then(|| Self::iodelay_measurement_port_pos(data, bounds, measurement_id))
            } else {
                end_track_option.map(|t| {
                    let track_size = Self::track_box_size(t);
                    let port_idx = Self::connection_port_index(t, conn.kind, conn.to_port, true);
                    Self::track_port_position(t, port_idx, t.position, track_size)
                })
            };

            if let (Some(start), Some(end)) = (start_point, end_point) {
                let start_edge = if let Some(track) = start_track_option {
                    Self::track_port_edge(
                        track,
                        Self::connection_port_index(track, conn.kind, conn.from_port, false),
                        false,
                    )
                } else {
                    TrackPortEdge::Right
                };
                let end_edge = if let Some(track) = end_track_option {
                    Self::track_port_edge(
                        track,
                        Self::connection_port_index(track, conn.kind, conn.to_port, true),
                        true,
                    )
                } else {
                    TrackPortEdge::Left
                };
                let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                if is_cubic_bezier_hit(start, c1, c2, end, cursor_position, 100, 12.0) {
                    clicked_connection = Some(idx);
                    break;
                }
            }
        }

        if let Some(idx) = clicked_connection {
            data.plugin_graph_selected_connections.clear();
            data.plugin_graph_selected_connectable_connections.clear();
            data.plugin_graph_selected_plugins.clear();
            return Some(Action::publish(Message::ConnectionViewSelectConnection(
                idx,
            )));
        }

        if let Some(action) = pending_action {
            return Some(action);
        }

        if data.shift {
            return Some(state.zoom_animation.begin_pan(cursor.position()?));
        }
        Some(Action::publish(Message::ConnectionViewDeselectAll))
    }
}
