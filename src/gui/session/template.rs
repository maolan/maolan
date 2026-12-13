use super::*;

impl Maolan {
    pub(in crate::gui) fn save_template(&self, path: String) -> std::io::Result<()> {
        let filename = "main.json";
        let template_root = PathBuf::from(path.clone());
        fs::create_dir_all(&path)?;
        fs::create_dir_all(template_root.join("plugins"))?;
        fs::create_dir_all(template_root.join("audio"))?;
        fs::create_dir_all(template_root.join("midi"))?;
        fs::create_dir_all(template_root.join("peaks"))?;

        let mut p = template_root.clone();
        p.push(filename);
        let file = File::create(&p)?;
        let state = self.state.read().expect("state lock poisoned");
        let tracks_width = match state.tracks_width {
            Length::Fixed(v) => v,
            _ => 200.0,
        };
        let mixer_height = match state.mixer_height {
            Length::Fixed(v) => v,
            _ => 300.0,
        };

        let mut tracks_json = serde_json::to_value(&state.tracks).map_err(io::Error::other)?;
        if let Some(tracks) = tracks_json.as_array_mut() {
            for track in tracks.iter_mut() {
                if let Some(audio) = track.get_mut("audio").and_then(Value::as_object_mut) {
                    audio.insert("clips".to_string(), Value::Array(vec![]));
                }

                if let Some(midi) = track.get_mut("midi").and_then(Value::as_object_mut) {
                    midi.insert("clips".to_string(), Value::Array(vec![]));
                }
                if let Some(obj) = track.as_object_mut() {
                    obj.insert("frozen".to_string(), Value::Bool(false));
                    obj.insert("frozen_audio_backup".to_string(), Value::Array(vec![]));
                    obj.insert("frozen_midi_backup".to_string(), Value::Array(vec![]));
                    obj.insert("frozen_render_clip".to_string(), Value::Null);
                }
            }
        }

        let graphs = {
            let mut graphs = serde_json::Map::new();
            for (track_name, (plugins, connections)) in &state.plugin_graphs_by_track {
                let id_to_index: std::collections::HashMap<usize, usize> = plugins
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let plugins_json: Vec<Value> = plugins
                    .iter()
                    .map(|p| {
                        let state_json = p.state.clone().unwrap_or(Value::Null);
                        let has_state = !state_json.is_null();
                        tracing::info!(%track_name, instance_id = p.instance_id, format = %p.format, has_state, "save: writing plugin state");
                        json!({"format": p.format, "uri": Self::plugin_save_uri(p), "state": state_json})
                    })
                    .collect();
                let conns_json: Vec<Value> = connections
                    .iter()
                    .filter_map(|c| {
                        let from_node = Self::plugin_node_to_json(&c.from_node, &id_to_index)?;
                        let to_node = Self::plugin_node_to_json(&c.to_node, &id_to_index)?;
                        Some(json!({
                            "from_node": from_node,
                            "from_port": c.from_port,
                            "to_node": to_node,
                            "to_port": c.to_port,
                            "kind": Self::kind_to_json(c.kind),
                        }))
                    })
                    .collect();
                let connectable_conns_json: Vec<Value> = state
                    .connectable_connections_by_track
                    .get(track_name)
                    .map(|conns| {
                        conns
                            .iter()
                            .filter(|c| Self::is_user_connectable_connection(c))
                            .filter_map(|c| Self::connectable_connection_to_json(c, &id_to_index))
                            .collect()
                    })
                    .unwrap_or_default();
                let disabled_defaults_json: Vec<Value> = state
                    .connectable_connections_by_track
                    .get(track_name)
                    .and_then(|actual| {
                        state
                            .tracks
                            .iter()
                            .find(|t| &t.name == track_name)
                            .map(|folder| {
                                Self::disabled_default_connections_json(
                                    folder,
                                    &state.tracks,
                                    actual,
                                )
                            })
                    })
                    .unwrap_or_default();
                let plugin_positions: serde_json::Map<String, Value> = state
                    .plugin_graph_plugin_positions
                    .get(track_name)
                    .map(|positions| {
                        plugins
                            .iter()
                            .enumerate()
                            .filter_map(|(idx, p)| {
                                positions
                                    .get(&p.instance_id)
                                    .map(|pos| (idx.to_string(), json!({ "x": pos.x, "y": pos.y })))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let visible_controllers = Self::visible_controllers_to_json(
                    &state.plugin_graph_visible_controllers,
                    track_name,
                    &id_to_index,
                );
                graphs.insert(
                    track_name.clone(),
                    json!({
                        "plugins": plugins_json,
                        "connections": conns_json,
                        "connectable_connections": connectable_conns_json,
                        "disabled_default_connections": disabled_defaults_json,
                        "plugin_positions": plugin_positions,
                        "visible_controllers": visible_controllers,
                    }),
                );
            }
            Value::Object(graphs)
        };

        let metadata_year = state.session_year.trim().parse::<u64>().ok();
        let metadata_track_number = state.session_track_number.trim().parse::<u64>().ok();
        let export_hw_out_ports: Vec<usize> =
            self.transfer.export_hw_out_ports.iter().copied().collect();

        let result = json!({
            "tracks": tracks_json,
            "modulators": &self.modulators,
            "connections": &state.connections,
            "graphs": graphs,
            "metadata": {
                "author": state.session_author.clone(),
                "album": state.session_album.clone(),
                "year": metadata_year,
                "track_number": metadata_track_number,
                "genre": state.session_genre.clone(),
                "scale_root": state.piano_scale_root.to_string(),
                "scale_mode": state.piano_scale.to_string(),
            },
            "transport": {
                "loop_range_samples": self.transport.loop_range_samples.map(|(start, end)| vec![start, end]),
                "session_range_samples": self.transport.session_range_samples.map(|(start, end)| vec![start, end]),
                "loop_enabled": self.transport.loop_enabled,
                "punch_range_samples": self.transport.punch_range_samples.map(|(start, end)| vec![start, end]),
                "punch_enabled": self.transport.punch_enabled,
                "metronome_enabled": self.transport.metronome_enabled,
                "sample_rate_hz": state.hw_sample_rate_hz,
                "period_frames": state.oss_period_frames,
                "hw_out_level": state.hw_out_level,
                "hw_out_balance": state.hw_out_balance,
                "tempo": state.tempo,
                "time_signature_num": state.time_signature_num,
                "time_signature_denom": state.time_signature_denom,
                "musical_key": state.musical_key.to_string(),
                "tempo_points": state
                    .tempo_points
                    .iter()
                    .map(|p| json!({ "sample": p.sample, "bpm": p.bpm }))
                    .collect::<Vec<_>>(),
                "time_signature_points": state
                    .time_signature_points
                    .iter()
                    .map(|p| {
                        json!({
                            "sample": p.sample,
                            "numerator": p.numerator,
                            "denominator": p.denominator
                        })
                    })
                    .collect::<Vec<_>>(),
            },
            "ui": {
                "tracks_width": tracks_width,
                "mixer_height": mixer_height,
                "zoom_visible_bars": self.ui.zoom_visible_bars,
                "snap_mode": self.timing.snap_mode,
                "midi_snap_mode": self.timing.midi_snap_mode,
            },
            "export": {
                "sample_rate_hz": self.transfer.export_sample_rate_hz,
                "format_wav": self.transfer.export_format_wav,
                "format_flac": self.transfer.export_format_flac,
                "format_mp3": self.transfer.export_format_mp3,
                "format_ogg": self.transfer.export_format_ogg,
                "bit_depth": Self::export_bit_depth_to_json(self.transfer.export_bit_depth),
                "dither": Self::export_dither_to_json(self.transfer.export_dither),
                "render_mode": Self::export_render_mode_to_json(self.transfer.export_render_mode),
                "hw_out_ports": export_hw_out_ports,
                "realtime_fallback": self.transfer.export_realtime_fallback,
                "normalize": self.transfer.export_normalize,
                "normalize_mode": Self::export_normalize_mode_to_json(self.transfer.export_normalize_mode),
                "normalize_dbfs_input": self.transfer.export_normalize_dbfs_input,
                "normalize_lufs_input": self.transfer.export_normalize_lufs_input,
                "normalize_dbtp_input": self.transfer.export_normalize_dbtp_input,
                "normalize_tp_limiter": self.transfer.export_normalize_tp_limiter,
                "master_limiter": self.transfer.export_master_limiter,
                "master_limiter_ceiling_input": self.transfer.export_master_limiter_ceiling_input,
            },

            "midi_learn_global": {
                "play_pause": state.global_midi_learn_play_pause,
                "stop": state.global_midi_learn_stop,
                "record_toggle": state.global_midi_learn_record_toggle,
            },
            "midi_learn_session": Self::session_midi_learn_json(&state)
        });
        serde_json::to_writer_pretty(file, &result)?;
        Ok(())
    }

    pub(in crate::gui) fn session_midi_learn_json(
        state: &crate::state::StateData,
    ) -> serde_json::Map<String, serde_json::Value> {
        use serde_json::{Map, Value};
        let mut slots = Map::new();
        for ((track_name, scene_index), binding) in &state.session_midi_learn_slots {
            let entry = slots
                .entry(track_name.clone())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(map) = entry {
                map.insert(
                    scene_index.to_string(),
                    serde_json::to_value(binding).unwrap_or(Value::Null),
                );
            }
        }
        let mut scenes = Map::new();
        for (scene_index, binding) in &state.session_midi_learn_scenes {
            scenes.insert(
                scene_index.to_string(),
                serde_json::to_value(binding).unwrap_or(Value::Null),
            );
        }
        let mut stop_track = Map::new();
        for (track_name, binding) in &state.session_midi_learn_stop_track {
            stop_track.insert(
                track_name.clone(),
                serde_json::to_value(binding).unwrap_or(Value::Null),
            );
        }
        let mut map = Map::new();
        map.insert("slots".to_string(), Value::Object(slots));
        map.insert("scenes".to_string(), Value::Object(scenes));
        map.insert("stop_track".to_string(), Value::Object(stop_track));
        map.insert(
            "stop_all".to_string(),
            serde_json::to_value(&state.session_midi_learn_stop_all).unwrap_or(Value::Null),
        );
        map
    }

    pub(in crate::gui) fn refresh_graph_then_save_track_template(
        &mut self,
        track_name: String,
        path: String,
    ) -> Task<Message> {
        self.pending.pending_save_path = Some(path.clone());
        self.pending.pending_save_track_name = Some(track_name.clone());
        let track_names: std::collections::HashSet<String> = self
            .collect_folder_member_names(&track_name)
            .into_iter()
            .collect();
        self.pending.pending_save_tracks = track_names.clone();
        self.pending.pending_save_clap_tracks = track_names.clone();
        self.pending.pending_save_clap_clips.clear();
        self.pending.pending_save_is_template = false;

        let tasks: Vec<Task<Message>> = track_names
            .into_iter()
            .flat_map(|name| {
                vec![
                    self.send(Action::TrackGetPluginGraph {
                        track_name: name.clone(),
                        include_state: true,
                    }),
                    self.send(Action::TrackSnapshotAllClapStates { track_name: name }),
                ]
            })
            .collect();

        self.state.write().expect("state lock poisoned").message =
            format!("Saving track template for {}", track_name);

        Task::batch(tasks)
    }

    pub(in crate::gui) fn load_track_template(
        &mut self,
        track_name: String,
        template_name: String,
    ) -> Task<Message> {
        use std::fs::File;
        use std::io::BufReader;

        let template_path = crate::config::daw_config_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("/tmp"))
            .join("track_templates")
            .join(&template_name)
            .join("track.json");

        let file = match File::open(&template_path) {
            Ok(f) => f,
            Err(e) => {
                return Task::done(Message::Response(Err(format!(
                    "Failed to open template: {}",
                    e
                ))));
            }
        };

        let reader = BufReader::new(file);
        let json: serde_json::Value = match serde_json::from_reader(reader) {
            Ok(j) => j,
            Err(e) => {
                return Task::done(Message::Response(Err(format!(
                    "Failed to parse template: {}",
                    e
                ))));
            }
        };
        let template_root = template_path.parent().unwrap_or(Path::new("."));
        let json = Self::resolve_collected_plugin_state_paths(&json, template_root);

        if let Some(value) = json["track"]["midi"].get("editor_view_mode")
            && let Ok(mode) =
                serde_json::from_value::<crate::message::MidiEditorViewMode>(value.clone())
        {
            let mut state = self.state.write().expect("state lock poisoned");
            if let Some(track) = state.tracks.iter_mut().find(|t| t.name == track_name) {
                track.midi.editor_view_mode = mode;
            }
        }

        let restore_actions = self.build_track_template_actions(&track_name, &json);

        if restore_actions.is_empty() {
            Task::done(Message::None)
        } else {
            Self::restore_actions_task(restore_actions)
        }
    }

    pub(in crate::gui) fn build_track_template_actions(
        &self,
        track_name: &str,
        json: &Value,
    ) -> Vec<Action> {
        let mut restore_actions = vec![];

        #[cfg(target_os = "macos")]
        let au_plugins = {
            let state = self.state.read().expect("state lock poisoned");
            state.au_plugins.clone()
        };
        let (vst3_plugins, clap_plugins) = {
            let state = self.state.read().expect("state lock poisoned");
            (state.vst3_plugins.clone(), state.clap_plugins.clone())
        };
        if let Some(graph) = json.get("graph").and_then(|g| g.as_object()) {
            // A saved connection list replaces the new track's default bypass,
            // including when the list is empty. Replay only the saved wiring.
            if graph.get("connections").is_some_and(Value::is_array) {
                restore_actions.push(Action::TrackClearDefaultPassthrough {
                    track_name: track_name.to_string(),
                });
            }
            let mut runtime_nodes = Vec::new();
            let mut next_instance_id = 0usize;

            if let Some(plugins) = graph.get("plugins").and_then(|p| p.as_array()) {
                for plugin in plugins {
                    if let Some(uri) = plugin.get("uri").and_then(|u| u.as_str()) {
                        match plugin.get("format").and_then(Value::as_str) {
                            #[cfg(unix)]
                            Some("LV2") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                        instance_id,
                                    ),
                                );
                                restore_actions.push(Action::TrackLoadLv2Plugin {
                                    track_name: track_name.to_string(),
                                    plugin_uri: uri.to_string(),
                                    instance_id: Some(instance_id),
                                });
                                if let Some(state) =
                                    plugin.get("state").and_then(Self::lv2_state_from_json)
                                {
                                    restore_actions.push(Action::TrackSetLv2PluginState {
                                        track_name: track_name.to_string(),
                                        instance_id,
                                        state,
                                    });
                                }
                            }
                            Some("VST3") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        instance_id,
                                    ),
                                );
                                if let Some(plugin_id) =
                                    Self::resolve_vst3_plugin_id(uri, &vst3_plugins)
                                {
                                    restore_actions.push(Action::TrackLoadVst3Plugin {
                                        track_name: track_name.to_string(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                }
                            }
                            #[cfg(target_os = "macos")]
                            Some("AU") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        instance_id,
                                    ),
                                );
                                if let Some(plugin_id) =
                                    Self::resolve_au_plugin_id(uri, &au_plugins)
                                {
                                    restore_actions.push(Action::TrackLoadAuPlugin {
                                        track_name: track_name.to_string(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::au_state_from_json(&plugin["state"])
                                    {
                                        restore_actions.push(Action::TrackAuRestoreState {
                                            track_name: track_name.to_string(),
                                            instance_id,
                                            state,
                                        });
                                    }
                                }
                            }
                            Some("CLAP") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        instance_id,
                                    ),
                                );
                                if let Some(plugin_id) =
                                    Self::resolve_clap_plugin_id(uri, &clap_plugins)
                                {
                                    restore_actions.push(Action::TrackLoadClapPlugin {
                                        track_name: track_name.to_string(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) =
                                        plugin.get("state").and_then(Self::clap_state_from_json)
                                    {
                                        restore_actions.push(Action::TrackClapRestoreState {
                                            track_name: track_name.to_string(),
                                            instance_id,
                                            state,
                                        });
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }

            if let Some(connections) = graph.get("connections").and_then(|c| c.as_array()) {
                for conn in connections {
                    let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                        &conn["from_node"],
                        &runtime_nodes,
                    ) else {
                        continue;
                    };
                    let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                        &conn["to_node"],
                        &runtime_nodes,
                    ) else {
                        continue;
                    };
                    let Some(kind) = Self::kind_from_json(&conn["kind"]) else {
                        continue;
                    };

                    let from_port = conn["from_port"].as_u64().unwrap_or(0) as usize;
                    let to_port = conn["to_port"].as_u64().unwrap_or(0) as usize;

                    restore_actions.push(match kind {
                        Kind::Audio => Action::TrackConnectPluginAudio {
                            track_name: track_name.to_string(),
                            from_node,
                            from_port,
                            to_node,
                            to_port,
                        },
                        Kind::MIDI => Action::TrackConnectPluginMidi {
                            track_name: track_name.to_string(),
                            from_node,
                            from_port,
                            to_node,
                            to_port,
                        },
                    });
                }
            }

            if let Some(positions) = graph.get("plugin_positions").and_then(Value::as_object) {
                let index_to_id: std::collections::HashMap<usize, usize> = runtime_nodes
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, node)| match node {
                        maolan_engine::message::PluginGraphNode::ClapPluginInstance(id)
                        | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(target_os = "macos")]
                        maolan_engine::message::PluginGraphNode::AuPluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(unix)]
                        maolan_engine::message::PluginGraphNode::Lv2PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        _ => None,
                    })
                    .collect();
                for (idx_str, pos_v) in positions {
                    if let (Some(idx), Some(x), Some(y)) = (
                        idx_str.parse::<usize>().ok(),
                        pos_v["x"].as_f64(),
                        pos_v["y"].as_f64(),
                    ) && let Some(&instance_id) = index_to_id.get(&idx)
                    {
                        self.state
                            .write()
                            .expect("state lock poisoned")
                            .plugin_graph_plugin_positions
                            .entry(track_name.to_string())
                            .or_default()
                            .insert(instance_id, Point::new(x as f32, y as f32));
                    }
                }
            }

            if let Some(controllers_v) = graph.get("visible_controllers") {
                let index_to_id: std::collections::HashMap<usize, usize> = runtime_nodes
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, node)| match node {
                        maolan_engine::message::PluginGraphNode::ClapPluginInstance(id)
                        | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(target_os = "macos")]
                        maolan_engine::message::PluginGraphNode::AuPluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(unix)]
                        maolan_engine::message::PluginGraphNode::Lv2PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        _ => None,
                    })
                    .collect();
                let controllers = Self::visible_controllers_from_json(controllers_v, &index_to_id);
                if !controllers.is_empty() {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .plugin_graph_visible_controllers
                        .entry(track_name.to_string())
                        .or_default()
                        .extend(controllers);
                }
            }

            if let Some(connectable_arr) = graph
                .get("connectable_connections")
                .and_then(Value::as_array)
            {
                let index_to_id: std::collections::HashMap<usize, usize> = runtime_nodes
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, node)| match node {
                        maolan_engine::message::PluginGraphNode::ClapPluginInstance(id)
                        | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(target_os = "macos")]
                        maolan_engine::message::PluginGraphNode::AuPluginInstance(id) => {
                            Some((idx, *id))
                        }
                        #[cfg(unix)]
                        maolan_engine::message::PluginGraphNode::Lv2PluginInstance(id) => {
                            Some((idx, *id))
                        }
                        _ => None,
                    })
                    .collect();
                for conn in Self::connectable_connections_from_json(
                    &Value::Array(connectable_arr.clone()),
                    &index_to_id,
                ) {
                    match conn.kind {
                        Kind::Audio => restore_actions.push(Action::TrackConnectAudio {
                            track_name: track_name.to_string(),
                            from: conn.from,
                            from_port: conn.from_port,
                            to: conn.to,
                            to_port: conn.to_port,
                        }),
                        Kind::MIDI => restore_actions.push(Action::TrackConnectMidi {
                            track_name: track_name.to_string(),
                            from: conn.from,
                            from_port: conn.from_port,
                            to: conn.to,
                            to_port: conn.to_port,
                        }),
                    }
                }
            }

            Self::apply_disabled_default_connections(
                track_name,
                &Value::Object(graph.clone()),
                &mut restore_actions,
            );
        }

        restore_actions
    }

    pub(in crate::gui) fn track_template_path(template_name: &str) -> std::path::PathBuf {
        crate::config::daw_config_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("/tmp"))
            .join("track_templates")
            .join(template_name)
            .join("track.json")
    }

    pub(in crate::gui) fn read_track_template_json(template_name: &str) -> Option<Value> {
        let path = Self::track_template_path(template_name);
        let file = File::open(&path).ok()?;
        let reader = BufReader::new(file);
        serde_json::from_reader(reader).ok()
    }

    pub(in crate::gui) fn flatten_folder_template(
        &self,
        value: &Value,
        parent_new_name: Option<String>,
        existing: &mut std::collections::HashSet<String>,
        members: &mut Vec<crate::state::PendingFolderTemplateMember>,
    ) {
        let original_name = value["track"]["name"].as_str().unwrap_or("").to_string();
        let new_name = Self::unique_track_name(&original_name, existing);

        members.push(crate::state::PendingFolderTemplateMember {
            new_name: new_name.clone(),
            track_json: value.clone(),
            parent_new_name,
        });

        if let Some(children) = value["children"].as_array() {
            for child in children {
                self.flatten_folder_template(child, Some(new_name.clone()), existing, members);
            }
        }
    }

    pub(in crate::gui) fn remap_connectable_ref(
        v: &mut Value,
        name_map: &std::collections::HashMap<String, String>,
    ) {
        if let Some(obj) = v.as_object_mut()
            && obj.get("type").and_then(Value::as_str) == Some("child_track")
            && let Some(name) = obj.get("name").and_then(Value::as_str)
            && let Some(new) = name_map.get(name)
        {
            obj.insert("name".to_string(), Value::String(new.clone()));
        }
    }

    pub(in crate::gui) fn remap_child_track_names_in_graph(
        graph: &mut Value,
        name_map: &std::collections::HashMap<String, String>,
    ) {
        if let Some(arr) = graph
            .get_mut("connectable_connections")
            .and_then(Value::as_array_mut)
        {
            for conn in arr {
                if let Some(obj) = conn.as_object_mut() {
                    Self::remap_connectable_ref(&mut obj["from"], name_map);
                    Self::remap_connectable_ref(&mut obj["to"], name_map);
                }
            }
        }
        if let Some(arr) = graph
            .get_mut("disabled_default_connections")
            .and_then(Value::as_array_mut)
        {
            for entry in arr {
                if let Some(name) = entry.get("child").and_then(Value::as_str)
                    && let Some(new) = name_map.get(name)
                {
                    entry["child"] = Value::String(new.clone());
                }
            }
        }
    }

    pub(in crate::gui) fn apply_folder_template(
        &mut self,
        target_name: String,
        template_name: String,
    ) -> Task<Message> {
        let Some(json) = Self::read_track_template_json(&template_name) else {
            return Task::done(Message::Response(Err(format!(
                "Failed to read folder template '{}'",
                template_name
            ))));
        };
        let template_root = Self::track_template_path(&template_name)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let json = Self::resolve_collected_plugin_state_paths(&json, &template_root);

        let mut existing: std::collections::HashSet<String> = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        let mut members = Vec::new();
        self.flatten_folder_template(&json, None, &mut existing, &mut members);

        if members.is_empty() {
            return Task::done(Message::Response(Err(
                "Folder template has no tracks".to_string()
            )));
        }

        let mut tasks = Vec::new();
        for member in &members {
            let track_json = &member.track_json["track"];
            let audio_ins = track_json["audio"]["ins"].as_u64().unwrap_or(0) as usize;
            let audio_outs = track_json["audio"]["outs"].as_u64().unwrap_or(0) as usize;
            let midi_ins = track_json["midi"]["ins"].as_u64().unwrap_or(0) as usize;
            let midi_outs = track_json["midi"]["outs"].as_u64().unwrap_or(0) as usize;
            let folder = track_json["is_folder"].as_bool().unwrap_or(false);
            let mixosc_addr = track_json["mixosc_addr"].as_str().map(String::from);

            tasks.push(self.send(Action::AddTrack {
                name: member.new_name.clone(),
                audio_ins,
                midi_ins,
                audio_outs,
                midi_outs,
                folder,
                mixosc_addr,
            }));
        }

        let remaining: std::collections::HashSet<String> =
            members.iter().map(|m| m.new_name.clone()).collect();
        self.state
            .write()
            .expect("state lock poisoned")
            .pending_folder_template_loads
            .push(crate::state::PendingFolderTemplateLoad {
                target_name,
                template_name,
                remaining,
                members,
            });

        Task::batch(tasks)
    }

    pub(in crate::gui) fn complete_folder_template_load(
        &mut self,
        load: &crate::state::PendingFolderTemplateLoad,
    ) -> Task<Message> {
        let name_map: std::collections::HashMap<String, String> = load
            .members
            .iter()
            .map(|m| {
                let original = m.track_json["track"]["name"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                (original, m.new_name.clone())
            })
            .collect();

        let mut actions = Vec::new();

        for member in &load.members {
            if let Some(parent_new_name) = &member.parent_new_name {
                actions.push(Action::TrackSetParent {
                    track_name: member.new_name.clone(),
                    parent_name: Some(parent_new_name.clone()),
                });
            }
        }

        for member in &load.members {
            let mut member_json = member.track_json.clone();
            if let Some(graph) = member_json.get_mut("graph") {
                Self::remap_child_track_names_in_graph(graph, &name_map);
            }
            actions.extend(self.build_track_template_actions(&member.new_name, &member_json));
        }

        if let Some(connections) = load.members[0]
            .track_json
            .get("connections")
            .and_then(Value::as_array)
        {
            for conn in connections {
                if let Ok(mut connection) =
                    serde_json::from_value::<crate::state::Connection>(conn.clone())
                {
                    if let Some(new) = name_map.get(&connection.from_track) {
                        connection.from_track = new.clone();
                    }
                    if let Some(new) = name_map.get(&connection.to_track) {
                        connection.to_track = new.clone();
                    }
                    actions.push(Action::Connect {
                        from_track: connection.from_track,
                        from_port: connection.from_port,
                        to_track: connection.to_track,
                        to_port: connection.to_port,
                        kind: connection.kind,
                    });
                }
            }
        }

        self.state
            .write()
            .expect("state lock poisoned")
            .message
            .clone_from(&format!("Applied folder template '{}'", load.template_name));

        Self::restore_actions_task(actions)
    }
}
