use super::*;

impl Graph {
    pub(super) fn handle_cursor_moved(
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
        if let Some(drag) = state.controller_drag.as_ref() {
            let pos = cursor.position().unwrap_or(cursor_position);
            let x = pos.x.clamp(drag.rect.x, drag.rect.x + drag.rect.width);
            let ratio = if drag.rect.width > 0.0 {
                (x - drag.rect.x) / drag.rect.width
            } else {
                0.0
            };
            let value = drag.min + ratio * (drag.max - drag.min);
            if let Some(controller) = data
                .plugin_graph_visible_controllers
                .get_mut(&drag.track_name)
                .and_then(|map| map.get_mut(&drag.instance_id))
                .and_then(|controllers| {
                    controllers.iter_mut().find(|c| c.param_id == drag.param_id)
                })
            {
                controller.value = value;
            }
            if let Some(plugin) = data
                .plugin_graph_plugins
                .iter()
                .find(|p| p.instance_id == drag.instance_id)
                && let Some(message) = Self::set_controller_value_message(
                    plugin,
                    &drag.track_name,
                    drag.param_id,
                    value,
                )
            {
                return Some(Action::publish(message));
            }
            return Some(Action::request_redraw());
        }

        // Controller context menu hover takes precedence when open.
        if let Some(menu) = data.plugin_graph_controller_menu.as_ref() {
            let track_name = menu.track_name.clone();
            let instance_id = menu.instance_id;
            let params = Self::controller_menu_params(data, &track_name, instance_id);
            let param_count = params.map(|p| p.len()).unwrap_or(0);
            let new_hovered =
                Self::controller_menu_item_index(menu, param_count, cursor_position, bounds);
            if menu.hovered != new_hovered {
                return Some(Action::publish(Message::PluginGraphControllerMenuHover(
                    new_hovered,
                )));
            }
            return Some(Action::request_redraw());
        }

        let mut new_h = None;

        let folder = self.folder_track(data);
        let folder_view = folder.is_some();
        if new_h.is_none()
            && let Some(folder) = folder
        {
            let in_count = Self::folder_input_count(folder);
            for j in 0..in_count {
                let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::folder_input_port_position(folder, j, bounds, hw_width),
                );
                if cursor_position.distance(pos) * zoom < 10.0 {
                    new_h = Some(Hovering::Port {
                        track_idx: HW_IN_ID.to_string(),
                        port_idx: j,
                        is_input: false,
                    });
                    break;
                }
            }
            if new_h.is_none() {
                let out_count = Self::folder_output_count(folder);
                for j in 0..out_count {
                    let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                        Self::folder_output_port_position(folder, j, bounds, hw_width),
                    );
                    if cursor_position.distance(pos) * zoom < 10.0 {
                        new_h = Some(Hovering::Port {
                            track_idx: HW_OUT_ID.to_string(),
                            port_idx: j,
                            is_input: true,
                        });
                        break;
                    }
                }
            }
        }

        if new_h.is_none()
            && !folder_view
            && let Some(hw_in) = &data.hw_in
        {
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
                    new_h = Some(Hovering::Port {
                        track_idx: HW_IN_ID.to_string(),
                        port_idx: j,
                        is_input: false,
                    });
                    break;
                }
            }
        }

        if new_h.is_none()
            && !folder_view
            && let Some(hw_out) = &data.hw_out
        {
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
                    new_h = Some(Hovering::Port {
                        track_idx: HW_OUT_ID.to_string(),
                        port_idx: j,
                        is_input: true,
                    });
                    break;
                }
            }
        }

        if new_h.is_none() && !folder_view && Self::iodelay_enabled(data) {
            for id in Self::iodelay_measurement_ids(data) {
                if cursor_position.distance(Self::iodelay_measurement_port_pos(data, bounds, id))
                    < 10.0
                {
                    new_h = Some(Hovering::Port {
                        track_idx: Self::iodelay_measurement_endpoint(id),
                        port_idx: 0,
                        is_input: true,
                    });
                    break;
                }
            }
            if new_h.is_none() {
                let out_pos = Self::iodelay_port_pos(data, bounds, false);
                if cursor_position.distance(out_pos) < 10.0 {
                    new_h = Some(Hovering::Port {
                        track_idx: IO_DELAY_ID.to_string(),
                        port_idx: 0,
                        is_input: false,
                    });
                }
            }
        }

        if new_h.is_none() && !folder_view {
            for (idx, device) in data.opened_midi_in_hw.iter().enumerate() {
                let port_pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::midi_hw_in_port_pos(data, device, idx, midi_hw_box_h, midi_hw_box_gap),
                );
                if cursor_position.distance(port_pos) * zoom < 10.0 {
                    new_h = Some(Hovering::Port {
                        track_idx: format!("{MIDI_HW_IN_ID}:{device}"),
                        port_idx: 0,
                        is_input: false,
                    });
                    break;
                }
            }
        }

        if new_h.is_none() && !folder_view {
            for (idx, device) in data.opened_midi_out_hw.iter().enumerate() {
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
                    new_h = Some(Hovering::Port {
                        track_idx: format!("{MIDI_HW_OUT_ID}:{device}"),
                        port_idx: 0,
                        is_input: true,
                    });
                    break;
                }
            }
        }

        let visible_names = self.visible_track_names(data);
        if new_h.is_none() {
            for track in data.tracks.iter().rev() {
                if !visible_names.contains(&track.name) {
                    continue;
                }
                let track_size = Self::track_box_size(track);
                let t_ins = track.primary_audio_ins() + track.midi.ins + track.return_count();
                for j in 0..t_ins {
                    let port_pos = Self::track_port_position(track, j, track.position, track_size);
                    if cursor_position.distance(port_pos) < 10.0 {
                        new_h = Some(Hovering::Port {
                            track_idx: track.name.clone(),
                            port_idx: j,
                            is_input: true,
                        });
                        break;
                    }
                }
                if new_h.is_some() {
                    break;
                }

                let t_outs = track.primary_audio_outs() + track.midi.outs + track.send_count();
                for j in 0..t_outs {
                    let port_pos =
                        Self::track_output_port_position(track, j, track.position, track_size);
                    if cursor_position.distance(port_pos) < 10.0 {
                        new_h = Some(Hovering::Port {
                            track_idx: track.name.clone(),
                            port_idx: j,
                            is_input: false,
                        });
                        break;
                    }
                }
                if new_h.is_some() {
                    break;
                }

                if Rectangle::new(track.position, track_size).contains(cursor_position) {
                    new_h = Some(Hovering::Track(track.name.clone()));
                    break;
                }
            }
        }

        if new_h.is_none() && self.effective_folder(data).is_some() {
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
                        new_h = Some(Hovering::PluginPort {
                            instance_id: plugin.instance_id,
                            port_idx: j,
                            is_input: true,
                        });
                        break;
                    }
                }
                if new_h.is_some() {
                    break;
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
                        new_h = Some(Hovering::PluginPort {
                            instance_id: plugin.instance_id,
                            port_idx: j,
                            is_input: false,
                        });
                        break;
                    }
                }
                if new_h.is_some() {
                    break;
                }

                let size = Self::plugin_box_size(plugin);
                if Rectangle::new(pos, size).contains(cursor_position) {
                    new_h = Some(Hovering::Plugin {
                        instance_id: plugin.instance_id,
                    });
                    break;
                }
            }
        }

        let mut redraw_needed = false;

        if let Some(ref mut conn) = data.connecting {
            conn.point = cursor_position;
            redraw_needed = true;
        }
        if let Some(mt) = data.moving_track.clone() {
            if mt.track_idx == Self::IO_DELAY_GENERATOR_UI_ID {
                data.iodelay_section["generator_position"] = serde_json::json!({
                    "x": cursor_position.x - mt.offset_x,
                    "y": cursor_position.y - mt.offset_y,
                });
                redraw_needed = true;
            } else if let Some(id) = Self::iodelay_measurement_ui_measurement_id(&mt.track_idx) {
                data.iodelay_section["measurement_positions"][id.to_string()] = serde_json::json!({
                    "x": cursor_position.x - mt.offset_x,
                    "y": cursor_position.y - mt.offset_y,
                });
                redraw_needed = true;
            } else if let Some(t) = data.tracks.iter_mut().find(|tr| tr.name == mt.track_idx) {
                if visible_names.contains(&mt.track_idx) {
                    t.position.x = cursor_position.x - mt.offset_x;
                    t.position.y = cursor_position.y - mt.offset_y;
                    redraw_needed = true;
                }
            } else if let Some(device) = mt.track_idx.strip_prefix(&format!("{MIDI_HW_IN_ID}:")) {
                data.midi_hw_in_positions.insert(
                    device.to_string(),
                    Point::new(screen_cursor.x - mt.offset_x, screen_cursor.y - mt.offset_y),
                );
                redraw_needed = true;
            } else if let Some(device) = mt.track_idx.strip_prefix(&format!("{MIDI_HW_OUT_ID}:")) {
                data.midi_hw_out_positions.insert(
                    device.to_string(),
                    Point::new(screen_cursor.x - mt.offset_x, screen_cursor.y - mt.offset_y),
                );
                redraw_needed = true;
            }
        }

        if let Some(ref mut conn) = data.plugin_graph_connecting {
            conn.point = cursor_position;
            redraw_needed = true;
        }
        if let Some(mp) = data.plugin_graph_moving_plugin.clone() {
            let track_name = data.plugin_graph_track.clone().unwrap_or_default();
            data.plugin_graph_plugin_positions
                .entry(track_name)
                .or_default()
                .insert(
                    mp.instance_id,
                    Point::new(
                        cursor_position.x - mp.offset_x,
                        cursor_position.y - mp.offset_y,
                    ),
                );
            redraw_needed = true;
        }

        if data.hovering != new_h {
            data.hovering = new_h;
            redraw_needed = true;
        }

        if redraw_needed {
            return Some(Action::request_redraw());
        }
        None
    }
}
