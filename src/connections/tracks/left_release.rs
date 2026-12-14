use super::*;

impl Graph {
    pub(super) fn handle_left_release(
        &self,
        state: &mut GraphState,
        data: &mut StateData,
        _screen_cursor: Point,
        cursor_position: Point,
        bounds: Rectangle,
        zoom: f32,
    ) -> Option<Action<Message>> {
        let hw_width = 70.0;
        let midi_hw_box_h = 24.0;
        let midi_hw_box_gap = 6.0;
        if state.controller_drag.take().is_some() {
            return Some(Action::request_redraw());
        }

        if data.plugin_graph_controller_menu.is_some() {
            return Some(Action::capture());
        }

        let mut positions_changed = false;

        if let Some(mp) = data.plugin_graph_moving_plugin.take() {
            let track_name = data.plugin_graph_track.clone().unwrap_or_default();
            let current_pos = data
                .plugin_graph_plugin_positions
                .get(&track_name)
                .and_then(|positions| positions.get(&mp.instance_id))
                .copied()
                .unwrap_or(mp.start_position);
            if current_pos != mp.start_position {
                positions_changed = true;
            }
        }

        if let Some(conn) = data.connecting.take() {
            let from_t = conn.from_track;
            let from_p = conn.from_port;
            let kind = conn.kind;
            let is_input = conn.is_input;
            let mut target_port = None;
            let visible_names = self.visible_track_names(data);

            if is_input {
                for track in data.tracks.iter() {
                    if !visible_names.contains(&track.name) {
                        continue;
                    }
                    let track_size = Self::track_box_size(track);
                    let total_outs =
                        track.primary_audio_outs() + track.midi.outs + track.send_count();
                    for j in 0..total_outs {
                        let port_pos =
                            Self::track_output_port_position(track, j, track.position, track_size);
                        if cursor_position.distance(port_pos) < 10.0 {
                            target_port = Some((track.name.clone(), j));
                            break;
                        }
                    }
                    if target_port.is_some() {
                        break;
                    }
                }

                if target_port.is_none() && from_t != HW_IN_ID {
                    if let Some(folder) = self.folder_track(data) {
                        let count = Self::folder_input_count(folder);
                        for j in 0..count {
                            let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                                Self::folder_input_port_position(folder, j, bounds, hw_width),
                            );
                            if cursor_position.distance(pos) * zoom < 10.0 {
                                target_port = Some((HW_IN_ID.to_string(), j));
                                break;
                            }
                        }
                    } else if let Some(hw_in) = &data.hw_in {
                        for j in 0..hw_in.channels {
                            let py = 50.0
                                + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32)
                                    * (j + 1) as f32;
                            if cursor_position.distance(
                                crate::connections::zoom::Viewport::new(data, bounds)
                                    .world(Point::new(hw_width, py)),
                            ) * zoom
                                < 10.0
                            {
                                target_port = Some((HW_IN_ID.to_string(), j));
                                break;
                            }
                        }
                    }
                }

                if target_port.is_none()
                    && from_t != IO_DELAY_ID
                    && self.effective_folder(data).is_none()
                    && Self::iodelay_enabled(data)
                {
                    let pos = Self::iodelay_port_pos(data, bounds, false);
                    if cursor_position.distance(pos) < 10.0 {
                        target_port = Some((IO_DELAY_ID.to_string(), 0));
                    }
                }

                if kind == Kind::MIDI
                    && target_port.is_none()
                    && self.effective_folder(data).is_none()
                {
                    for (idx, device) in data.opened_midi_in_hw.iter().enumerate() {
                        let port_pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::midi_hw_in_port_pos(
                                data,
                                device,
                                idx,
                                midi_hw_box_h,
                                midi_hw_box_gap,
                            ),
                        );
                        if cursor_position.distance(port_pos) * zoom < 10.0 {
                            target_port = Some((format!("{MIDI_HW_IN_ID}:{device}"), 0));
                            break;
                        }
                    }
                }
            } else {
                for track in data.tracks.iter() {
                    if !visible_names.contains(&track.name) {
                        continue;
                    }
                    let track_size = Self::track_box_size(track);
                    let total_ins =
                        track.primary_audio_ins() + track.midi.ins + track.return_count();
                    for j in 0..total_ins {
                        let port_pos =
                            Self::track_port_position(track, j, track.position, track_size);
                        if cursor_position.distance(port_pos) < 10.0 {
                            target_port = Some((track.name.clone(), j));
                            break;
                        }
                    }
                    if target_port.is_some() {
                        break;
                    }
                }

                if target_port.is_none() && from_t != HW_OUT_ID {
                    if let Some(folder) = self.folder_track(data) {
                        let count = Self::folder_output_count(folder);
                        for j in 0..count {
                            let pos = crate::connections::zoom::Viewport::new(data, bounds).world(
                                Self::folder_output_port_position(folder, j, bounds, hw_width),
                            );
                            if cursor_position.distance(pos) * zoom < 10.0 {
                                target_port = Some((HW_OUT_ID.to_string(), j));
                                break;
                            }
                        }
                    } else if let Some(hw_out) = &data.hw_out {
                        for j in 0..hw_out.channels {
                            let py = 50.0
                                + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32)
                                    * (j + 1) as f32;
                            if cursor_position.distance(
                                crate::connections::zoom::Viewport::new(data, bounds)
                                    .world(Point::new(bounds.width - hw_width, py)),
                            ) * zoom
                                < 10.0
                            {
                                target_port = Some((HW_OUT_ID.to_string(), j));
                                break;
                            }
                        }
                    }
                }

                if target_port.is_none()
                    && (!Self::is_iodelay_node(&from_t) || from_t == IO_DELAY_ID)
                    && self.effective_folder(data).is_none()
                    && Self::iodelay_enabled(data)
                {
                    for id in Self::iodelay_measurement_ids(data) {
                        let pos = Self::iodelay_measurement_port_pos(data, bounds, id);
                        if cursor_position.distance(pos) < 10.0 {
                            target_port = Some((Self::iodelay_measurement_endpoint(id), 0));
                            break;
                        }
                    }
                }

                if kind == Kind::MIDI
                    && target_port.is_none()
                    && self.effective_folder(data).is_none()
                {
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
                            target_port = Some((format!("{MIDI_HW_OUT_ID}:{device}"), 0));
                            break;
                        }
                    }
                }
            }

            if target_port.is_none()
                && self.effective_folder(data).is_some()
                && (from_t == HW_IN_ID || from_t == HW_OUT_ID || visible_names.contains(&from_t))
            {
                let plugin_hits = self.plugin_only_port_hits(data, bounds, hw_width);
                let radius = if kind == Kind::Audio {
                    PORT_HIT_RADIUS
                } else {
                    MIDI_HIT_RADIUS
                };
                let target = Self::closest_plugin_port_hit(
                    &plugin_hits
                        .iter()
                        .filter(|p| p.is_input != is_input && can_connect_kinds(p.kind, kind))
                        .cloned()
                        .collect::<Vec<_>>(),
                    cursor_position,
                    radius,
                    zoom,
                );
                if let Some(target) = target {
                    let target_ref = Self::plugin_node_to_connectable_ref(&target.node)?;
                    if from_t == HW_IN_ID || from_t == HW_OUT_ID {
                        let (from_node, from_port, to_node, to_port) = if is_input {
                            (
                                target.node,
                                target.port,
                                PluginGraphNode::TrackOutput,
                                from_p,
                            )
                        } else {
                            (
                                PluginGraphNode::TrackInput,
                                from_p,
                                target.node,
                                target.port,
                            )
                        };
                        if let Some(action) = self.plugin_graph_connection_actions(
                            data, from_node, from_port, to_node, to_port, kind,
                        ) {
                            return Some(action);
                        }
                    } else {
                        let source_track = data.tracks.iter().find(|t| t.name == from_t)?;
                        let source_ref = ConnectableRef::ChildTrack(source_track.name.clone());
                        if is_input {
                            // Drag started on a child-track input; target is a plugin output.
                            // Signal flows plugin output -> child input.
                            let engine_port =
                                Self::track_port_to_engine_index(source_track, from_p, true).1;
                            return self.connectable_connection_actions(
                                data,
                                target_ref,
                                target.port,
                                source_ref,
                                engine_port,
                                kind,
                            );
                        } else {
                            // Drag started on a child-track output; target is a plugin input.
                            // Signal flows child output -> plugin input.
                            let engine_port =
                                Self::track_port_to_engine_index(source_track, from_p, false).1;
                            return self.connectable_connection_actions(
                                data,
                                source_ref,
                                engine_port,
                                target_ref,
                                target.port,
                                kind,
                            );
                        }
                    }
                }
            }

            if let Some((to_t_name, to_p)) = target_port {
                if self.effective_folder(data).is_some()
                    && ((from_t == HW_IN_ID && to_t_name == HW_OUT_ID && !is_input)
                        || (from_t == HW_OUT_ID && to_t_name == HW_IN_ID && is_input))
                {
                    let (input_port, output_port) = if from_t == HW_IN_ID {
                        (from_p, to_p)
                    } else {
                        (to_p, from_p)
                    };
                    return self.connectable_connection_actions(
                        data,
                        ConnectableRef::TrackInput,
                        input_port,
                        ConnectableRef::TrackOutput,
                        output_port,
                        kind,
                    );
                }

                if from_t == to_t_name
                    && let Some(track) = data.tracks.iter().find(|t| t.name == from_t)
                {
                    let (input_port, output_port) = if is_input {
                        (
                            Self::track_port_to_engine_index(track, from_p, true).1,
                            Self::track_port_to_engine_index(track, to_p, false).1,
                        )
                    } else {
                        (
                            Self::track_port_to_engine_index(track, to_p, true).1,
                            Self::track_port_to_engine_index(track, from_p, false).1,
                        )
                    };
                    let action = if kind == Kind::Audio {
                        EngineAction::TrackConnectAudio {
                            track_name: from_t,
                            from: ConnectableRef::TrackInput,
                            from_port: input_port,
                            to: ConnectableRef::TrackOutput,
                            to_port: output_port,
                        }
                    } else {
                        EngineAction::TrackConnectMidi {
                            track_name: from_t,
                            from: ConnectableRef::TrackInput,
                            from_port: input_port,
                            to: ConnectableRef::TrackOutput,
                            to_port: output_port,
                        }
                    };
                    return Some(Action::publish(Message::Request(action)));
                }

                if self.effective_folder(data).is_some()
                    && visible_names.contains(&from_t)
                    && (to_t_name == HW_IN_ID || to_t_name == HW_OUT_ID)
                    && let Some(source_track) = data.tracks.iter().find(|t| t.name == from_t)
                {
                    let source_ref = ConnectableRef::ChildTrack(source_track.name.clone());
                    if is_input {
                        let engine_port =
                            Self::track_port_to_engine_index(source_track, from_p, true).1;
                        return self.connectable_connection_actions(
                            data,
                            ConnectableRef::TrackInput,
                            to_p,
                            source_ref,
                            engine_port,
                            kind,
                        );
                    } else {
                        let engine_port =
                            Self::track_port_to_engine_index(source_track, from_p, false).1;
                        return self.connectable_connection_actions(
                            data,
                            source_ref,
                            engine_port,
                            ConnectableRef::TrackOutput,
                            to_p,
                            kind,
                        );
                    }
                }

                if self.effective_folder(data).is_some()
                    && (from_t == HW_IN_ID || from_t == HW_OUT_ID)
                    && visible_names.contains(&to_t_name)
                    && let Some(target_track) = data.tracks.iter().find(|t| t.name == to_t_name)
                {
                    let target_ref = ConnectableRef::ChildTrack(target_track.name.clone());
                    if is_input {
                        let engine_port =
                            Self::track_port_to_engine_index(target_track, to_p, false).1;
                        return self.connectable_connection_actions(
                            data,
                            target_ref,
                            engine_port,
                            ConnectableRef::TrackOutput,
                            from_p,
                            kind,
                        );
                    } else {
                        let engine_port =
                            Self::track_port_to_engine_index(target_track, to_p, true).1;
                        return self.connectable_connection_actions(
                            data,
                            ConnectableRef::TrackInput,
                            from_p,
                            target_ref,
                            engine_port,
                            kind,
                        );
                    }
                }

                let folder_name = self.effective_folder(data);
                let from_t = if self.effective_folder(data).is_some() && from_t == HW_IN_ID {
                    folder_name.clone().unwrap()
                } else {
                    from_t
                };
                let to_t_name = if self.effective_folder(data).is_some() && to_t_name == HW_OUT_ID {
                    folder_name.unwrap()
                } else {
                    to_t_name
                };
                let target_track_option = data.tracks.iter().find(|t| t.name == to_t_name);

                let is_target_midi_hw =
                    to_t_name.starts_with(MIDI_HW_IN_ID) || to_t_name.starts_with(MIDI_HW_OUT_ID);
                let target_kind = if Self::is_iodelay_node(&to_t_name) {
                    Kind::Audio
                } else if to_t_name == HW_IN_ID || to_t_name == HW_OUT_ID {
                    if let Some(folder) = self.folder_track(data) {
                        Self::track_port_kind(folder, to_p, to_t_name == HW_IN_ID)
                    } else {
                        Kind::Audio
                    }
                } else if is_target_midi_hw {
                    Kind::MIDI
                } else {
                    target_track_option
                        .map(|t| Self::track_port_kind(t, to_p, !is_input))
                        .unwrap_or(Kind::Audio)
                };

                if can_connect_kinds(kind, target_kind) {
                    let is_source_hw_audio = from_t == HW_IN_ID || from_t == HW_OUT_ID;
                    let is_source_midi_hw =
                        from_t.starts_with(MIDI_HW_IN_ID) || from_t.starts_with(MIDI_HW_OUT_ID);
                    let is_source_iodelay = from_t == IO_DELAY_ID;

                    let parallel_count = if data.shift {
                        let src_count = if is_source_hw_audio {
                            if let Some(folder) = self.folder_track(data) {
                                if from_t == HW_IN_ID {
                                    Self::folder_input_count(folder).saturating_sub(from_p)
                                } else {
                                    Self::folder_output_count(folder).saturating_sub(from_p)
                                }
                            } else {
                                data.hw_in
                                    .as_ref()
                                    .map(|h| h.channels.saturating_sub(from_p))
                                    .unwrap_or(0)
                            }
                        } else if is_source_midi_hw || is_source_iodelay {
                            1usize.saturating_sub(from_p)
                        } else if let Some(t) = data.tracks.iter().find(|t| t.name == from_t) {
                            let total = if is_input {
                                t.primary_audio_ins() + t.midi.ins + t.return_count()
                            } else {
                                t.primary_audio_outs() + t.midi.outs + t.send_count()
                            };
                            (from_p..total)
                                .take_while(|&p| Self::track_port_kind(t, p, is_input) == kind)
                                .count()
                        } else {
                            0
                        };
                        let tgt_count = if to_t_name == HW_IN_ID || to_t_name == HW_OUT_ID {
                            if let Some(folder) = self.folder_track(data) {
                                if to_t_name == HW_IN_ID {
                                    Self::folder_input_count(folder).saturating_sub(to_p)
                                } else {
                                    Self::folder_output_count(folder).saturating_sub(to_p)
                                }
                            } else {
                                let hw = if !is_input { &data.hw_in } else { &data.hw_out };
                                hw.as_ref()
                                    .map(|h| h.channels.saturating_sub(to_p))
                                    .unwrap_or(0)
                            }
                        } else if is_target_midi_hw || Self::is_iodelay_node(&to_t_name) {
                            1usize.saturating_sub(to_p)
                        } else if let Some(t) = target_track_option {
                            let total = if !is_input {
                                t.primary_audio_ins() + t.midi.ins + t.return_count()
                            } else {
                                t.primary_audio_outs() + t.midi.outs + t.send_count()
                            };
                            (to_p..total)
                                .take_while(|&p| Self::track_port_kind(t, p, !is_input) == kind)
                                .count()
                        } else {
                            0
                        };
                        src_count.min(tgt_count).max(1)
                    } else {
                        1
                    };

                    let mut actions = Vec::with_capacity(parallel_count);
                    for offset in 0..parallel_count {
                        let f_p_idx =
                            if is_source_hw_audio || is_source_midi_hw || is_source_iodelay {
                                from_p + offset
                            } else {
                                let t = data.tracks.iter().find(|t| t.name == from_t).unwrap();
                                Self::track_port_to_engine_index(t, from_p + offset, is_input).1
                            };

                        let t_p_idx = if to_t_name == HW_IN_ID
                            || to_t_name == HW_OUT_ID
                            || Self::is_iodelay_node(&to_t_name)
                            || is_target_midi_hw
                        {
                            to_p + offset
                        } else {
                            let t = target_track_option.unwrap();
                            Self::track_port_to_engine_index(t, to_p + offset, !is_input).1
                        };

                        let (final_from, final_f_p, final_to, final_t_p) = if is_input {
                            (to_t_name.clone(), t_p_idx, from_t.clone(), f_p_idx)
                        } else {
                            (from_t.clone(), f_p_idx, to_t_name.clone(), t_p_idx)
                        };

                        actions.push(EngineAction::Connect {
                            from_track: final_from,
                            from_port: final_f_p,
                            to_track: final_to,
                            to_port: final_t_p,
                            kind,
                        });
                    }

                    if actions.len() == 1 {
                        return Some(Action::publish(Message::Request(
                            actions.into_iter().next().unwrap(),
                        )));
                    } else {
                        return Some(Action::publish(Message::RequestBatch(actions)));
                    }
                }
            }
        }
        if let Some(connecting) = data.plugin_graph_connecting.take() {
            let hits = self.plugin_port_hits(data, bounds, hw_width);
            let radius = if connecting.kind == Kind::Audio {
                PORT_HIT_RADIUS
            } else {
                MIDI_HIT_RADIUS
            };
            let target = Self::closest_plugin_port_hit(
                &hits
                    .iter()
                    .filter(|p| {
                        p.is_input != connecting.is_input
                            && can_connect_kinds(p.kind, connecting.kind)
                    })
                    .cloned()
                    .collect::<Vec<_>>(),
                cursor_position,
                radius,
                zoom,
            );
            if let Some(target) = target {
                let from_node = connecting.from_node.clone();
                let (from_node, from_port, to_node, to_port) = if connecting.is_input {
                    (target.node, target.port, from_node, connecting.from_port)
                } else {
                    (from_node, connecting.from_port, target.node, target.port)
                };
                if let Some(action) = self.plugin_graph_connection_actions(
                    data,
                    from_node,
                    from_port,
                    to_node,
                    to_port,
                    connecting.kind,
                ) {
                    return Some(action);
                }
            }

            // Allow dropping a plugin port onto a child-track port.
            if self.effective_folder(data).is_some() {
                let visible_names = self.visible_track_names(data);
                for track in data
                    .tracks
                    .iter()
                    .filter(|t| visible_names.contains(&t.name))
                {
                    let size = Self::track_box_size(track);
                    if connecting.is_input {
                        let total_outs =
                            track.primary_audio_outs() + track.midi.outs + track.send_count();
                        for j in 0..total_outs {
                            if Self::track_port_kind(track, j, false) != connecting.kind {
                                continue;
                            }
                            let pos =
                                Self::track_output_port_position(track, j, track.position, size);
                            if cursor_position.distance(pos) < radius {
                                let engine_port =
                                    Self::track_port_to_engine_index(track, j, false).1;
                                let from = ConnectableRef::ChildTrack(track.name.clone());
                                let to =
                                    Self::plugin_node_to_connectable_ref(&connecting.from_node)?;
                                if let Some(action) = self.connectable_connection_actions(
                                    data,
                                    from,
                                    engine_port,
                                    to,
                                    connecting.from_port,
                                    connecting.kind,
                                ) {
                                    return Some(action);
                                }
                            }
                        }
                    } else {
                        let total_ins =
                            track.primary_audio_ins() + track.midi.ins + track.return_count();
                        for j in 0..total_ins {
                            if Self::track_port_kind(track, j, true) != connecting.kind {
                                continue;
                            }
                            let pos = Self::track_port_position(track, j, track.position, size);
                            if cursor_position.distance(pos) < radius {
                                let engine_port =
                                    Self::track_port_to_engine_index(track, j, true).1;
                                let from =
                                    Self::plugin_node_to_connectable_ref(&connecting.from_node)?;
                                let to = ConnectableRef::ChildTrack(track.name.clone());
                                if let Some(action) = self.connectable_connection_actions(
                                    data,
                                    from,
                                    connecting.from_port,
                                    to,
                                    engine_port,
                                    connecting.kind,
                                ) {
                                    return Some(action);
                                }
                            }
                        }
                    }
                }
            }
            return Some(Action::request_redraw());
        }
        if let Some(mt) = data.moving_track.as_ref() {
            let rect = if mt.track_idx == Self::IO_DELAY_GENERATOR_UI_ID {
                Some(Self::iodelay_box_rect(data, bounds, true))
            } else {
                Self::iodelay_measurement_ui_measurement_id(&mt.track_idx)
                    .map(|id| Self::iodelay_measurement_box_rect(data, bounds, id))
            };
            if let Some(rect) = rect {
                positions_changed |= Point::new(rect.x, rect.y) != mt.start_position;
            }
        }
        if let Some(mt) = data.moving_track.take()
            && !mt.track_idx.starts_with(MIDI_HW_IN_ID)
            && !mt.track_idx.starts_with(MIDI_HW_OUT_ID)
            && let Some(t) = data.tracks.iter().find(|tr| tr.name == mt.track_idx)
            && t.position != mt.start_position
        {
            positions_changed = true;
        }
        if positions_changed {
            return Some(Action::publish(Message::ConnectionPositionsChanged));
        }
        Some(Action::request_redraw())
    }
}
