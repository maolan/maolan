use super::{
    CLIENT, CollectResourceFinish, CollectToSessionOperation, Maolan, PluginInstanceRef,
    field_groups::TransferState,
};
use crate::{
    consts::{MAX_TEMPO_BPM, MIN_TEMPO_BPM, state_ids::METRONOME_TRACK_ID},
    message::Message,
    state::{AudioBackendOption, Connection, ConnectionViewSelection},
};
use maolan_engine::{
    kind::Kind,
    message::{
        Action, ConnectableConnection, ConnectableRef, DEFAULT_FADE_SAMPLES, GlobalMidiLearnTarget,
        Message as EngineMessage, clamp_fade_samples,
    },
};
use maolan_widgets::iced::{Length, Point, Task};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufReader, BufWriter},
    path::{Path, PathBuf},
    time::Instant,
};

impl Maolan {
    fn should_restore_jack_routing(backend: &AudioBackendOption) -> bool {
        #[cfg(unix)]
        {
            matches!(backend, AudioBackendOption::Jack)
        }
        #[cfg(not(unix))]
        {
            let _ = backend;
            false
        }
    }

    fn jack_routing_for_save(
        state: &crate::state::StateData,
    ) -> Option<maolan_engine::message::JackGraphInfo> {
        if Self::should_restore_jack_routing(&state.selected_backend)
            && (!state.jack_graph.ports.is_empty() || !state.jack_graph.connections.is_empty())
        {
            Some(state.jack_graph.clone())
        } else {
            state.jack_session_routing.clone()
        }
    }

    fn clip_clap_snapshot_targets(&self, track_names: &[String]) -> Vec<(String, usize, usize)> {
        let state = self.state.read().expect("state lock poisoned");
        track_names
            .iter()
            .filter_map(|track_name| {
                state
                    .tracks
                    .iter()
                    .find(|track| track.name == *track_name)
                    .map(|track| (track_name, track))
            })
            .flat_map(|(track_name, track)| {
                track
                    .audio
                    .clips
                    .iter()
                    .enumerate()
                    .flat_map(move |(clip_idx, clip)| {
                        clip.plugin_graph_json
                            .as_ref()
                            .and_then(|graph| graph.get("plugins"))
                            .and_then(Value::as_array)
                            .into_iter()
                            .flat_map(move |plugins| {
                                plugins.iter().enumerate().filter_map(move |(idx, plugin)| {
                                    let is_clap = plugin
                                        .get("format")
                                        .and_then(Value::as_str)
                                        .is_some_and(|format| format.eq_ignore_ascii_case("CLAP"));
                                    let has_uri =
                                        plugin.get("uri").and_then(Value::as_str).is_some();
                                    if !is_clap || !has_uri {
                                        return None;
                                    }

                                    let instance_id = plugins
                                        .iter()
                                        .take(idx)
                                        .filter(|p| p.get("uri").and_then(Value::as_str).is_some())
                                        .count();
                                    Some((track_name.clone(), clip_idx, instance_id))
                                })
                            })
                    })
            })
            .collect()
    }

    fn export_render_mode_to_json(mode: crate::message::ExportRenderMode) -> Value {
        Value::String(
            match mode {
                crate::message::ExportRenderMode::Mixdown => "mixdown",
                crate::message::ExportRenderMode::StemsPostFader => "stems_post_fader",
                crate::message::ExportRenderMode::StemsPreFader => "stems_pre_fader",
            }
            .to_string(),
        )
    }

    fn export_render_mode_from_json(value: Option<&Value>) -> crate::message::ExportRenderMode {
        match value.and_then(Value::as_str) {
            Some("stems_post_fader") => crate::message::ExportRenderMode::StemsPostFader,
            Some("stems_pre_fader") => crate::message::ExportRenderMode::StemsPreFader,
            _ => crate::message::ExportRenderMode::Mixdown,
        }
    }

    fn export_bit_depth_to_json(depth: crate::message::ExportBitDepth) -> Value {
        Value::String(
            match depth {
                crate::message::ExportBitDepth::Int16 => "int16",
                crate::message::ExportBitDepth::Int24 => "int24",
                crate::message::ExportBitDepth::Int32 => "int32",
                crate::message::ExportBitDepth::Float32 => "float32",
            }
            .to_string(),
        )
    }

    fn export_bit_depth_from_json(value: Option<&Value>) -> crate::message::ExportBitDepth {
        match value.and_then(Value::as_str) {
            Some("int16") => crate::message::ExportBitDepth::Int16,
            Some("int32") => crate::message::ExportBitDepth::Int32,
            Some("float32") => crate::message::ExportBitDepth::Float32,
            _ => crate::message::ExportBitDepth::Int24,
        }
    }

    fn export_dither_to_json(dither: crate::message::ExportDither) -> Value {
        Value::String(
            match dither {
                crate::message::ExportDither::None => "none",
                crate::message::ExportDither::Rectangular => "rectangular",
                crate::message::ExportDither::Triangular => "triangular",
            }
            .to_string(),
        )
    }

    fn export_dither_from_json(value: Option<&Value>) -> crate::message::ExportDither {
        match value.and_then(Value::as_str) {
            Some("none") => crate::message::ExportDither::None,
            Some("rectangular") => crate::message::ExportDither::Rectangular,
            Some("triangular") => crate::message::ExportDither::Triangular,
            _ => crate::message::ExportDither::Triangular,
        }
    }

    fn musical_key_from_json(value: Option<&Value>) -> crate::state::MusicalKey {
        value
            .and_then(Value::as_str)
            .and_then(|s| s.parse().ok())
            .unwrap_or_default()
    }

    fn export_normalize_mode_to_json(mode: crate::message::ExportNormalizeMode) -> Value {
        Value::String(
            match mode {
                crate::message::ExportNormalizeMode::Peak => "peak",
                crate::message::ExportNormalizeMode::Loudness => "loudness",
            }
            .to_string(),
        )
    }

    fn export_normalize_mode_from_json(
        value: Option<&Value>,
    ) -> crate::message::ExportNormalizeMode {
        match value.and_then(Value::as_str) {
            Some("loudness") => crate::message::ExportNormalizeMode::Loudness,
            _ => crate::message::ExportNormalizeMode::Peak,
        }
    }

    pub(super) fn restore_actions_task(actions: Vec<Action>) -> Task<Message> {
        let restores_session = actions
            .iter()
            .any(|a| matches!(a, Action::BeginSessionRestore));
        Task::perform(
            async move {
                for action in actions {
                    CLIENT
                        .send(EngineMessage::Request(action))
                        .await
                        .map_err(|e| e.to_string())?;
                }
                Ok(())
            },
            move |result| {
                if restores_session {
                    Message::SessionRestoreSendFinished(result)
                } else {
                    Message::SendMessageFinished(result)
                }
            },
        )
    }

    fn plugin_save_uri(p: &maolan_engine::message::PluginGraphPlugin) -> String {
        match p.format.as_str() {
            "CLAP" | "VST3" | "AU" => {
                if p.plugin_id.is_empty() {
                    p.uri.clone()
                } else {
                    p.plugin_id.clone()
                }
            }
            _ => p.uri.clone(),
        }
    }

    fn push_mpe_restore_actions(
        track_name: &str,
        mpe_state: &maolan_engine::midi::mpe::MpeState,
        actions: &mut Vec<maolan_engine::message::Action>,
    ) {
        for zone in [mpe_state.lower(), mpe_state.upper()].into_iter().flatten() {
            let member_count = zone.member_channels.clone().count().min(15) as u8;
            actions.push(maolan_engine::message::Action::TrackSetMpeZone {
                track_name: track_name.to_string(),
                manager_channel: zone.manager_channel,
                member_count,
            });
            actions.push(
                maolan_engine::message::Action::TrackSetMpePitchBendSensitivity {
                    track_name: track_name.to_string(),
                    channel: zone.manager_channel,
                    semitones: zone.manager_pitch_bend_semitones,
                },
            );
            for member_channel in zone.member_channels.clone() {
                actions.push(
                    maolan_engine::message::Action::TrackSetMpePitchBendSensitivity {
                        track_name: track_name.to_string(),
                        channel: member_channel,
                        semitones: zone.member_pitch_bend_semitones,
                    },
                );
            }
        }
    }

    fn visible_controllers_to_json(
        visible_controllers: &std::collections::HashMap<
            String,
            std::collections::HashMap<usize, Vec<crate::state::ShownPluginController>>,
        >,
        track_name: &str,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Value {
        let mut result = serde_json::Map::new();
        if let Some(controllers) = visible_controllers.get(track_name) {
            for (instance_id, controllers) in controllers {
                if let Some(&idx) = id_to_index.get(instance_id) {
                    let arr: Vec<Value> = controllers
                        .iter()
                        .map(|c| {
                            json!({
                                "param_id": c.param_id,
                                "name": c.name,
                                "value": c.value,
                                "min": c.min,
                                "max": c.max,
                            })
                        })
                        .collect();
                    if !arr.is_empty() {
                        result.insert(idx.to_string(), Value::Array(arr));
                    }
                }
            }
        }
        Value::Object(result)
    }

    fn visible_controllers_from_json(
        value: &Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> std::collections::HashMap<usize, Vec<crate::state::ShownPluginController>> {
        let mut result = std::collections::HashMap::new();
        if let Some(obj) = value.as_object() {
            for (idx_str, controllers_v) in obj {
                if let (Some(idx), Some(controllers_arr)) =
                    (idx_str.parse::<usize>().ok(), controllers_v.as_array())
                    && let Some(&instance_id) = index_to_id.get(&idx)
                {
                    let controllers: Vec<crate::state::ShownPluginController> = controllers_arr
                        .iter()
                        .filter_map(|c| {
                            Some(crate::state::ShownPluginController {
                                param_id: c.get("param_id").and_then(Value::as_u64)? as u32,
                                name: c.get("name").and_then(Value::as_str)?.to_string(),
                                value: c.get("value").and_then(Value::as_f64)? as f32,
                                min: c.get("min").and_then(Value::as_f64)? as f32,
                                max: c.get("max").and_then(Value::as_f64)? as f32,
                            })
                        })
                        .collect();
                    if !controllers.is_empty() {
                        result.insert(instance_id, controllers);
                    }
                }
            }
        }
        result
    }

    fn plugin_positions_from_json(
        value: &Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> std::collections::HashMap<usize, Point> {
        let mut result = std::collections::HashMap::new();
        if let Some(obj) = value.as_object() {
            for (idx_str, pos_v) in obj {
                if let (Some(idx), Some(pos_obj)) =
                    (idx_str.parse::<usize>().ok(), pos_v.as_object())
                    && let Some(&instance_id) = index_to_id.get(&idx)
                {
                    let x = pos_obj.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    let y = pos_obj.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    result.insert(instance_id, Point::new(x, y));
                }
            }
        }
        result
    }

    /// Returns the default child->folder output connections that are currently
    /// missing. These are persisted so that disabling a child's feed to the
    /// folder output survives a session reload.
    fn disabled_default_connections_json(
        folder: &crate::state::Track,
        tracks: &[crate::state::Track],
        actual: &[ConnectableConnection],
    ) -> Vec<Value> {
        let mut disabled = Vec::new();
        for child in tracks
            .iter()
            .filter(|t| t.parent_track.as_deref() == Some(folder.name.as_str()))
        {
            let audio_out_count = folder.primary_audio_outs.min(child.primary_audio_outs);
            for port in 0..audio_out_count {
                let expected = ConnectableConnection {
                    from: ConnectableRef::ChildTrack(child.name.clone()),
                    from_port: port,
                    to: ConnectableRef::TrackOutput,
                    to_port: port,
                    kind: Kind::Audio,
                };
                if !actual.contains(&expected) {
                    disabled.push(json!({
                        "child": child.name.clone(),
                        "from_port": port,
                        "to_port": port,
                        "kind": Self::kind_to_json(Kind::Audio),
                    }));
                }
            }
            let midi_out_count = folder.midi.outs.min(child.midi.outs);
            for port in 0..midi_out_count {
                let folder_port = folder.primary_audio_outs + port;
                let expected = ConnectableConnection {
                    from: ConnectableRef::ChildTrack(child.name.clone()),
                    from_port: port,
                    to: ConnectableRef::TrackOutput,
                    to_port: folder_port,
                    kind: Kind::MIDI,
                };
                if !actual.contains(&expected) {
                    disabled.push(json!({
                        "child": child.name.clone(),
                        "from_port": port,
                        "to_port": folder_port,
                        "kind": Self::kind_to_json(Kind::MIDI),
                    }));
                }
            }
        }
        disabled
    }

    /// A graph without plugin payload can still carry routing that must be
    /// replayed on load: folder inner connections (connectable connections
    /// between the folder's children, inputs, outputs, and plugins) and
    /// disabled default child connections.
    fn graph_has_connectable_restore_payload(graph_v: &Value) -> bool {
        graph_v["connectable_connections"]
            .as_array()
            .is_some_and(|connections| !connections.is_empty())
            || graph_v["disabled_default_connections"]
                .as_array()
                .is_some_and(|disabled| !disabled.is_empty())
    }

    fn apply_disabled_default_connections(
        track_name: &str,
        graph_v: &Value,
        restore_actions: &mut Vec<Action>,
    ) {
        let Some(disabled_arr) = graph_v["disabled_default_connections"].as_array() else {
            return;
        };
        for entry in disabled_arr {
            let Some(child) = entry["child"].as_str() else {
                continue;
            };
            let from_port = entry["from_port"].as_u64().unwrap_or(0) as usize;
            let to_port = entry["to_port"].as_u64().unwrap_or(0) as usize;
            let Some(kind) = Self::kind_from_json(&entry["kind"]) else {
                continue;
            };
            match kind {
                Kind::Audio => restore_actions.push(Action::TrackDisconnectAudio {
                    track_name: track_name.to_string(),
                    from: ConnectableRef::ChildTrack(child.to_string()),
                    from_port,
                    to: ConnectableRef::TrackOutput,
                    to_port,
                }),
                Kind::MIDI => restore_actions.push(Action::TrackDisconnectMidi {
                    track_name: track_name.to_string(),
                    from: ConnectableRef::ChildTrack(child.to_string()),
                    from_port,
                    to: ConnectableRef::TrackOutput,
                    to_port,
                }),
            }
        }
    }

    fn resolve_clap_plugin_id(
        stored: &str,
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
    ) -> Option<String> {
        if let Some((_, id)) = stored.rsplit_once("::") {
            return Some(id.to_string());
        }
        if stored.contains('/') {
            return clap_plugins
                .iter()
                .find(|info| info.path == stored)
                .map(|info| info.id.clone())
                .or_else(|| Some(stored.to_string()));
        }
        clap_plugins
            .iter()
            .find(|info| info.id == stored)
            .map(|info| info.id.clone())
            .or_else(|| Some(stored.to_string()))
    }

    fn resolve_vst3_plugin_id(
        stored: &str,
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
    ) -> Option<String> {
        if stored.contains('/') || stored.contains('\\') {
            return vst3_plugins
                .iter()
                .find(|info| info.path == stored)
                .map(|info| info.id.clone())
                .or_else(|| Some(stored.to_string()));
        }
        vst3_plugins
            .iter()
            .find(|info| info.id == stored)
            .map(|info| info.id.clone())
            .or_else(|| Some(stored.to_string()))
    }

    #[cfg(target_os = "macos")]
    fn resolve_au_plugin_id(
        stored: &str,
        au_plugins: &[maolan_engine::au::AuPluginInfo],
    ) -> Option<String> {
        au_plugins
            .iter()
            .find(|info| info.id == stored)
            .map(|info| info.id.clone())
            .or_else(|| Some(stored.to_string()))
    }

    pub(super) fn save_template(&self, path: String) -> std::io::Result<()> {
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

    fn session_midi_learn_json(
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

    pub(super) fn refresh_graph_then_save_track_template(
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

    pub(super) fn load_track_template(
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

    fn build_track_template_actions(&self, track_name: &str, json: &Value) -> Vec<Action> {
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

    fn track_template_path(template_name: &str) -> std::path::PathBuf {
        crate::config::daw_config_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from("/tmp"))
            .join("track_templates")
            .join(template_name)
            .join("track.json")
    }

    fn read_track_template_json(template_name: &str) -> Option<Value> {
        let path = Self::track_template_path(template_name);
        let file = File::open(&path).ok()?;
        let reader = BufReader::new(file);
        serde_json::from_reader(reader).ok()
    }

    fn flatten_folder_template(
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

    fn remap_connectable_ref(v: &mut Value, name_map: &std::collections::HashMap<String, String>) {
        if let Some(obj) = v.as_object_mut()
            && obj.get("type").and_then(Value::as_str) == Some("child_track")
            && let Some(name) = obj.get("name").and_then(Value::as_str)
            && let Some(new) = name_map.get(name)
        {
            obj.insert("name".to_string(), Value::String(new.clone()));
        }
    }

    fn remap_child_track_names_in_graph(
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

    pub(super) fn apply_folder_template(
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

    pub(super) fn complete_folder_template_load(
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

    pub(super) fn copy_track_from_branch(
        &self,
        session_root: &std::path::Path,
        source_branch: &str,
        source_track_name: &str,
    ) -> Result<Task<Message>, String> {
        use std::collections::HashSet;
        use std::fs::File;
        use std::io::BufReader;

        let current_path = session_root.join(format!("{}.json", self.session_branch));
        let source_path = session_root.join(format!("{}.json", source_branch));

        let current_json: serde_json::Value = {
            let file = File::open(&current_path)
                .map_err(|e| format!("Failed to open current branch: {e}"))?;
            serde_json::from_reader(BufReader::new(file))
                .map_err(|e| format!("Failed to parse current branch: {e}"))?
        };
        let source_json: serde_json::Value = {
            let file = File::open(&source_path)
                .map_err(|e| format!("Failed to open source branch: {e}"))?;
            serde_json::from_reader(BufReader::new(file))
                .map_err(|e| format!("Failed to parse source branch: {e}"))?
        };

        let source_tracks = source_json
            .get("tracks")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No tracks in source branch".to_string())?;
        let source_track = source_tracks
            .iter()
            .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(source_track_name))
            .ok_or_else(|| {
                format!(
                    "Track '{}' not found in branch '{}'",
                    source_track_name, source_branch
                )
            })?
            .clone();

        let current_tracks = current_json
            .get("tracks")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No tracks in current branch".to_string())?;
        let existing_names: HashSet<String> = current_tracks
            .iter()
            .filter_map(|t| t.get("name").and_then(|v| v.as_str()).map(String::from))
            .collect();

        let target_name = if existing_names.contains(source_track_name) {
            let mut n = 2;
            loop {
                let candidate = format!("{} {}", source_track_name, n);
                if !existing_names.contains(&candidate) {
                    break candidate;
                }
                n += 1;
            }
        } else {
            source_track_name.to_string()
        };

        let mut target_track = source_track;
        if let Some(obj) = target_track.as_object_mut() {
            obj.insert(
                "name".to_string(),
                serde_json::Value::String(target_name.clone()),
            );
        }

        let mut new_current = current_json;

        if let Some(tracks) = new_current.get_mut("tracks").and_then(|v| v.as_array_mut()) {
            tracks.push(target_track);
        }

        if let Some(graphs) = source_json.get("graphs").and_then(|v| v.as_object())
            && let Some(track_graph) = graphs.get(source_track_name)
            && let Some(new_graphs) = new_current
                .get_mut("graphs")
                .and_then(|v| v.as_object_mut())
        {
            new_graphs.insert(target_name.clone(), track_graph.clone());
        }

        let current_connections = new_current
            .get_mut("connections")
            .and_then(|v| v.as_array_mut())
            .ok_or_else(|| "No connections in current branch".to_string())?;

        let existing_conns: HashSet<String> =
            current_connections.iter().map(|c| c.to_string()).collect();

        if let Some(connections) = source_json.get("connections").and_then(|v| v.as_array()) {
            for conn in connections {
                let Some(conn_obj) = conn.as_object() else {
                    continue;
                };
                let from_track = conn_obj.get("from_track").and_then(|v| v.as_str());
                let to_track = conn_obj.get("to_track").and_then(|v| v.as_str());

                let involves_source =
                    from_track == Some(source_track_name) || to_track == Some(source_track_name);
                if !involves_source {
                    continue;
                }

                let other_track = if from_track == Some(source_track_name) {
                    to_track
                } else {
                    from_track
                };
                let other_exists = other_track
                    .map(|name| existing_names.contains(name))
                    .unwrap_or(true);
                if !other_exists {
                    continue;
                }

                let mut new_conn = conn.clone();
                if let Some(new_conn_obj) = new_conn.as_object_mut() {
                    if from_track == Some(source_track_name) {
                        new_conn_obj.insert(
                            "from_track".to_string(),
                            serde_json::Value::String(target_name.clone()),
                        );
                    }
                    if to_track == Some(source_track_name) {
                        new_conn_obj.insert(
                            "to_track".to_string(),
                            serde_json::Value::String(target_name.clone()),
                        );
                    }
                }

                let conn_str = new_conn.to_string();
                if !existing_conns.contains(&conn_str) {
                    current_connections.push(new_conn);
                }
            }
        }

        let file = File::create(&current_path)
            .map_err(|e| format!("Failed to write current branch: {e}"))?;
        serde_json::to_writer_pretty(file, &new_current)
            .map_err(|e| format!("Failed to serialize current branch: {e}"))?;

        let session_root = session_root.to_path_buf();
        Ok(Task::perform(
            async move { session_root },
            crate::message::Message::LoadSessionPath,
        ))
    }

    fn collect_folder_member_names(&self, root_name: &str) -> Vec<String> {
        let state = self.state.read().expect("state lock poisoned");
        let mut result = vec![root_name.to_string()];
        let mut i = 0;
        while i < result.len() {
            let parent = result[i].clone();
            for track in &state.tracks {
                if track.parent_track.as_deref() == Some(&parent) && !result.contains(&track.name) {
                    result.push(track.name.clone());
                }
            }
            i += 1;
        }
        result
    }

    fn track_template_json(
        &self,
        track_name: &str,
        state: &crate::state::StateData,
    ) -> Option<Value> {
        let track = state.tracks.iter().find(|t| t.name == track_name)?;

        let mut track_json = serde_json::to_value(track).ok()?;
        if let Some(audio) = track_json.get_mut("audio").and_then(Value::as_object_mut) {
            audio.insert("clips".to_string(), Value::Array(vec![]));
        }
        if let Some(midi) = track_json.get_mut("midi").and_then(Value::as_object_mut) {
            midi.insert("clips".to_string(), Value::Array(vec![]));
        }

        let graph = {
            if let Some((plugins, connections)) = state.plugin_graphs_by_track.get(track_name) {
                let id_to_index: std::collections::HashMap<usize, usize> = plugins
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let plugins_json: Vec<Value> = plugins
                    .iter()
                    .map(|p| {
                        let state_json = p.state.clone().unwrap_or(Value::Null);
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
                            .find(|t| t.name == track_name)
                            .map(|folder| {
                                Self::disabled_default_connections_json(
                                    folder,
                                    &state.tracks,
                                    actual,
                                )
                            })
                    })
                    .unwrap_or_default();
                let visible_controllers = Self::visible_controllers_to_json(
                    &state.plugin_graph_visible_controllers,
                    track_name,
                    &id_to_index,
                );
                json!({
                    "plugins": plugins_json,
                    "connections": conns_json,
                    "connectable_connections": connectable_conns_json,
                    "disabled_default_connections": disabled_defaults_json,
                    "visible_controllers": visible_controllers,
                })
            } else {
                Value::Null
            }
        };

        Some(json!({
            "track": track_json,
            "graph": graph,
        }))
    }

    fn build_folder_template_children(
        &self,
        parent_name: &str,
        state: &crate::state::StateData,
    ) -> Vec<Value> {
        state
            .tracks
            .iter()
            .filter(|t| t.parent_track.as_deref() == Some(parent_name))
            .map(|child| {
                let mut value = self
                    .track_template_json(&child.name, state)
                    .unwrap_or(Value::Null);
                if let Some(obj) = value.as_object_mut() {
                    let children = self.build_folder_template_children(&child.name, state);
                    if !children.is_empty() {
                        obj.insert("children".to_string(), Value::Array(children));
                    }
                }
                value
            })
            .collect()
    }

    pub(super) fn collect_track_template_resources(
        &mut self,
        track_name: &str,
        path: String,
    ) -> Task<Message> {
        if self.pending.collect_to_session_operation.is_some() {
            self.state.write().expect("state lock poisoned").message =
                "A plugin resource collection is already in progress".to_string();
            return Task::none();
        }

        let member_names: std::collections::HashSet<String> = self
            .collect_folder_member_names(track_name)
            .into_iter()
            .collect();
        let clap_refs = {
            let state = self.state.read().expect("state lock poisoned");
            member_names
                .iter()
                .flat_map(|name| {
                    state
                        .plugin_graphs_by_track
                        .get(name)
                        .into_iter()
                        .flat_map(|(plugins, _)| plugins.iter())
                        .filter(|plugin| plugin.format.eq_ignore_ascii_case("CLAP"))
                        .map(|plugin| PluginInstanceRef::Track {
                            track_name: name.clone(),
                            instance_id: plugin.instance_id,
                        })
                })
                .collect::<std::collections::HashSet<_>>()
        };

        if clap_refs.is_empty() {
            return self.save_track_as_template(track_name, path);
        }

        let template_root = PathBuf::from(&path);
        let data_dir = template_root.join("data");
        if let Err(error) = fs::create_dir_all(&data_dir) {
            self.state.write().expect("state lock poisoned").message =
                format!("Failed to create template data directory: {error}");
            return Task::none();
        }

        self.pending.collect_to_session_operation = Some(CollectToSessionOperation {
            session_root: template_root,
            data_dir: data_dir.clone(),
            pending_clap_refs: clap_refs.clone(),
            pending_state_refs: Default::default(),
            copied_files: HashMap::new(),
            groove_count: 0,
            finish: CollectResourceFinish::SaveTrackTemplate {
                track_name: track_name.to_string(),
                path,
            },
        });

        for plugin_ref in &clap_refs {
            Self::send_clap_collect_resources_action(plugin_ref, &data_dir);
        }
        self.state.write().expect("state lock poisoned").message =
            format!("Collecting plugin files for track template '{track_name}'...");
        Task::none()
    }

    pub(super) fn save_track_as_template(&self, track_name: &str, path: String) -> Task<Message> {
        let result = (|| -> std::io::Result<()> {
            let template_root = PathBuf::from(&path);
            fs::create_dir_all(&path)?;
            fs::create_dir_all(template_root.join("plugins"))?;

            let mut p = template_root.clone();
            p.push("track.json");
            let file = File::create(&p)?;

            let state = self.state.read().expect("state lock poisoned");

            let track = state
                .tracks
                .iter()
                .find(|t| t.name == track_name)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Track not found"))?;

            let mut result = self
                .track_template_json(track_name, &state)
                .unwrap_or(Value::Null);

            if track.is_folder {
                if let Some(obj) = result.as_object_mut() {
                    let children = self.build_folder_template_children(track_name, &state);
                    if !children.is_empty() {
                        obj.insert("children".to_string(), Value::Array(children));
                    }

                    let member_names: std::collections::HashSet<String> = self
                        .collect_folder_member_names(track_name)
                        .into_iter()
                        .collect();
                    let internal_connections: Vec<&crate::state::Connection> = state
                        .connections
                        .iter()
                        .filter(|c| {
                            member_names.contains(&c.from_track)
                                && member_names.contains(&c.to_track)
                        })
                        .collect();
                    obj.insert(
                        "connections".to_string(),
                        serde_json::to_value(internal_connections).unwrap_or(Value::Array(vec![])),
                    );
                }
            } else {
                let track_connections: Vec<&crate::state::Connection> = state
                    .connections
                    .iter()
                    .filter(|c| c.from_track == track_name || c.to_track == track_name)
                    .collect();
                if let Some(obj) = result.as_object_mut() {
                    obj.insert(
                        "connections".to_string(),
                        serde_json::to_value(track_connections).unwrap_or(Value::Array(vec![])),
                    );
                }
            }

            serde_json::to_writer_pretty(file, &result)?;
            Ok(())
        })();

        if let Err(e) = result {
            Task::done(Message::Response(Err(format!(
                "Failed to save track template: {}",
                e
            ))))
        } else {
            Task::done(Message::None)
        }
    }

    fn existing_peak_file_rel(clip: &Value) -> Option<String> {
        let rel = clip.get("peaks_file")?.as_str()?;
        let path = Path::new(rel);
        let mut components = path.components();
        if !matches!(
            components.next(),
            Some(std::path::Component::Normal(root)) if root == "peaks"
        ) || !matches!(components.next(), Some(std::path::Component::Normal(_)))
            || !components.all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return None;
        }
        Some(rel.to_string())
    }

    pub(super) fn save(&self, path: String) -> std::io::Result<()> {
        let filename = format!("{}.json", self.session_branch);
        let session_root = PathBuf::from(path.clone());
        let mut p = session_root.clone();
        p.push(&filename);
        fs::create_dir_all(&path)?;
        fs::create_dir_all(session_root.join("plugins"))?;
        fs::create_dir_all(session_root.join("data"))?;
        fs::create_dir_all(session_root.join("audio"))?;
        fs::create_dir_all(session_root.join("midi"))?;
        fs::create_dir_all(session_root.join("grooves"))?;
        fs::create_dir_all(session_root.join("peaks"))?;
        fs::create_dir_all(session_root.join("pitch"))?;
        {
            let mut state = self.state.write().expect("state lock poisoned");
            for track in &mut state.tracks {
                for clip in &mut track.audio.clips {
                    clip.ensure_id();
                }
                for clip in &mut track.midi.clips {
                    clip.ensure_id();
                }
            }
            for clip in &mut state.unused_audio_clips {
                clip.ensure_id();
            }
            for clip in &mut state.unused_midi_clips {
                clip.ensure_id();
            }
        }
        let file = File::create(&p)?;
        let mut peak_file_updates = Vec::new();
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
            for (track_idx, track) in tracks.iter_mut().enumerate() {
                let track_name = track["name"].as_str().unwrap_or("").to_string();
                let state_track = state.tracks.get(track_idx);
                if let Some(audio_clips) = track
                    .get_mut("audio")
                    .and_then(|m| m.get_mut("clips"))
                    .and_then(Value::as_array_mut)
                {
                    for (clip_idx, clip) in audio_clips.iter_mut().enumerate() {
                        let clip_name = clip
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let existing_rel = Self::existing_peak_file_rel(clip);
                        let source_path = session_root.join(&clip_name);
                        if let Some(rel) = existing_rel.as_ref() {
                            let abs = session_root.join(rel);
                            if Self::peak_cache_is_fresh(&source_path, &clip_name, &abs) {
                                if let Err(err) = Self::read_peak_cache_metadata(&abs)
                                    && err.kind() == io::ErrorKind::NotFound
                                    && let Some(metadata) =
                                        Self::peak_cache_source_metadata(&source_path, &clip_name)
                                {
                                    Self::write_peak_cache_metadata(&abs, &metadata)?;
                                }
                                continue;
                            }
                        }

                        let cache_metadata =
                            Self::peak_cache_source_metadata(&source_path, &clip_name);
                        let mut peaks = state_track
                            .and_then(|t| t.audio.clips.get(clip_idx))
                            .map(|c| c.peaks.clone())
                            .unwrap_or_default();
                        if peaks.is_empty()
                            && source_path.exists()
                            && let Ok(computed) = Self::compute_audio_clip_peaks(&source_path)
                        {
                            peaks = computed;
                        }
                        if !peaks.is_empty() {
                            let rel = existing_rel.unwrap_or_else(|| {
                                Self::build_peak_file_rel(&track_name, clip_idx, &clip_name)
                            });
                            let abs = session_root.join(&rel);
                            if let Some(parent) = abs.parent() {
                                fs::create_dir_all(parent)?;
                            }
                            let peak_json = json!({
                                "version": 1,
                                "track": track_name,
                                "clip": clip_name,
                                "peaks": peaks.as_ref(),
                            });
                            let peak_file = File::create(&abs)?;
                            serde_json::to_writer_pretty(BufWriter::new(peak_file), &peak_json)?;
                            if let Some(metadata) = cache_metadata {
                                Self::write_peak_cache_metadata(&abs, &metadata)?;
                            }
                            clip["peaks_file"] = Value::String(rel.clone());
                            peak_file_updates.push((track_idx, clip_idx, Some(rel)));
                        } else if existing_rel.is_some() && source_path.is_file() {
                            clip["peaks_file"] = Value::Null;
                            peak_file_updates.push((track_idx, clip_idx, None));
                        }
                    }
                }
                let Some(midi_clips) = track
                    .get_mut("midi")
                    .and_then(|m| m.get_mut("clips"))
                    .and_then(Value::as_array_mut)
                else {
                    continue;
                };
                for clip in midi_clips {
                    let Some(name) = clip.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let lower = name.to_ascii_lowercase();
                    if !(lower.ends_with(".mid") || lower.ends_with(".midi")) {
                        continue;
                    }
                    let src_path = {
                        let p = PathBuf::from(name);
                        if p.is_absolute() {
                            p
                        } else {
                            let in_session = session_root.join(&p);
                            if in_session.exists() { in_session } else { p }
                        }
                    };
                    let basename = Path::new(name)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("clip.mid");
                    let rel = format!("midi/{basename}");
                    let dst_path = session_root.join(&rel);
                    if src_path.exists()
                        && src_path.is_file()
                        && src_path != dst_path
                        && let Err(_err) = fs::copy(&src_path, &dst_path)
                    {}
                    clip["name"] = Value::String(rel);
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
        let jack_routing = Self::jack_routing_for_save(&state);
        let connections: Vec<Connection> = state
            .connections
            .iter()
            .filter(|conn| conn.from_track != conn.to_track)
            .cloned()
            .collect();
        let result = json!({
            "tracks": tracks_json,
            "unused_audio_clips": serde_json::to_value(&state.unused_audio_clips).unwrap_or(Value::Array(vec![])),
            "unused_midi_clips": serde_json::to_value(&state.unused_midi_clips).unwrap_or(Value::Array(vec![])),
            "modulators": &self.modulators,
            "iodelay": &state.iodelay_section,
            "connections": connections,
            "jack_routing": jack_routing,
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
            "midi_learn_session": Self::session_midi_learn_json(&state),
            "session_matrix": state.session.clone(),
        });
        drop(state);
        if !peak_file_updates.is_empty() {
            let mut state = self.state.write().expect("state lock poisoned");
            for (track_idx, clip_idx, peaks_file) in peak_file_updates {
                if let Some(clip) = state
                    .tracks
                    .get_mut(track_idx)
                    .and_then(|track| track.audio.clips.get_mut(clip_idx))
                {
                    clip.peaks_file = peaks_file;
                }
            }
        }
        serde_json::to_writer_pretty(file, &result)?;
        let commit_dir = session_root
            .join(".maolan_commits")
            .join(&self.session_branch);
        fs::create_dir_all(&commit_dir)?;
        let commit_filename = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let commit_path = commit_dir.join(format!("{}.json", commit_filename));
        fs::copy(&p, &commit_path)?;
        Ok(())
    }

    pub(super) fn load(&mut self, path: String) -> std::io::Result<Task<Message>> {
        let restore_actions = self.load_restore_actions(path)?;
        // Hide the editable session before the asynchronous sender starts.
        // Only the engine's EndSessionRestore response makes it ready.
        self.session_ops.session_restore_in_progress = true;
        Ok(Self::restore_actions_task(restore_actions))
    }

    fn load_restore_actions(&mut self, path: String) -> std::io::Result<Vec<Action>> {
        let load_start = Instant::now();
        let shared_restore_actions = crate::session_restore::load_session_restore_actions(
            &PathBuf::from(path.clone()),
            &self.session_branch,
        )
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        tracing::debug!(
            path = %path,
            actions = shared_restore_actions.len(),
            "shared session restore action builder completed"
        );
        let mut restore_actions: Vec<Action> = vec![
            Action::BeginSessionRestore,
            Action::SetSessionPath(path.clone()),
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::PlayPause,
                binding: None,
            },
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::Stop,
                binding: None,
            },
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::RecordToggle,
                binding: None,
            },
        ];
        let mut frozen_tracks: Vec<String> = Vec::new();

        let mut warnings: Vec<String> = Vec::new();
        let session_root = PathBuf::from(path.clone());
        self.pending.pending_peak_file_loads.clear();
        self.pending.pending_peak_rebuilds.clear();
        self.transport.midi_clip_previews.clear();
        self.pending.pending_midi_clip_previews.clear();
        self.pending.pending_track_freeze_restore.clear();
        self.pending.pending_track_midi_editor_view_mode.clear();
        self.pending.pending_track_freeze_bounce.clear();
        let existing_tracks: Vec<String> = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        for name in existing_tracks {
            restore_actions.push(Action::RemoveTrack(name));
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.connections.clear();
            state.selected.clear();
            state.selected_clips.clear();
            state.connection_view_selection = ConnectionViewSelection::None;
            state.clap_plugins_by_track.clear();
            state.clap_states_by_track.clear();
            state.vst3_states_by_track.clear();
            #[cfg(target_os = "macos")]
            state.au_states_by_track.clear();
            state.global_midi_learn_play_pause = None;
            state.global_midi_learn_stop = None;
            state.global_midi_learn_record_toggle = None;
            state.session_author.clear();
            state.session_album.clear();
            state.session_year.clear();
            state.session_track_number.clear();
            state.session_genre.clear();
            state.piano_scale_root = crate::message::PianoScaleRoot::C;
            state.piano_scale = crate::message::PianoScale::Major;
            state.piano_scale_chord_selection =
                crate::message::PianoScaleChordSelection::Scale(crate::message::PianoScale::Major);
            state.plugin_graphs_by_track.clear();
            state.connectable_connections_by_track.clear();
        }
        let filename = format!("{}.json", self.session_branch);
        let mut p = PathBuf::from(path.clone());
        p.push(&filename);
        let file = File::open(&p)?;
        let reader = BufReader::new(file);
        let session: Value = serde_json::from_reader(reader)?;
        let loaded_jack_routing = session
            .get("jack_routing")
            .filter(|value| !value.is_null())
            .and_then(|value| {
                serde_json::from_value::<maolan_engine::message::JackGraphInfo>(value.clone()).ok()
            });
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.jack_session_routing = loaded_jack_routing.clone();
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.iodelay_section = session
                .get("iodelay")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            state.iodelay_report = None;
            if !state.iodelay_section["enabled"].as_bool().unwrap_or(false)
                && let Some(connections) = session.get("connections").and_then(Value::as_array)
            {
                state.connections.extend(
                    connections
                        .iter()
                        .filter_map(|connection| {
                            serde_json::from_value::<crate::state::Connection>(connection.clone())
                                .ok()
                        })
                        .filter(|connection| {
                            connection.from_track == crate::state::IO_DELAY_ID
                                || connection.to_track == crate::state::IO_DELAY_ID
                        }),
                );
            }
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session = session
                .get("session_matrix")
                .and_then(|matrix| {
                    serde_json::from_value::<crate::state::SessionMatrix>(matrix.clone()).ok()
                })
                .unwrap_or_default();
        }
        // Drop any session slots, selected slots, or session MIDI-learn bindings
        // that refer to tracks which no longer exist.
        {
            let track_names: std::collections::HashSet<String> = {
                let state = self.state.read().expect("state lock poisoned");
                state.tracks.iter().map(|t| t.name.clone()).collect()
            };
            let mut state = self.state.write().expect("state lock poisoned");
            state
                .session
                .slots
                .retain(|name, _| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .selected_slots
                .retain(|(name, _)| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .session_midi_learn_slots
                .retain(|(name, _), _| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .session_midi_learn_stop_track
                .retain(|name, _| name != METRONOME_TRACK_ID && track_names.contains(name));
        }
        #[cfg(unix)]
        if let Some(graphs) = session.get("graphs").and_then(Value::as_object) {
            let (lv2_plugins, vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (
                    state.lv2_plugins.clone(),
                    state.vst3_plugins.clone(),
                    state.clap_plugins.clone(),
                )
            };
            #[cfg(target_os = "macos")]
            let au_plugins = self
                .state
                .read()
                .expect("state lock poisoned")
                .au_plugins
                .clone();
            #[cfg(not(target_os = "macos"))]
            let au_plugins = [];
            let snapshots = graphs
                .iter()
                .filter_map(|(track_name, graph)| {
                    let snapshot = Self::plugin_graph_snapshot_from_json(
                        Some(graph),
                        &lv2_plugins,
                        &vst3_plugins,
                        &clap_plugins,
                        &au_plugins,
                    );
                    (!snapshot.0.is_empty() || !snapshot.1.is_empty())
                        .then(|| (track_name.clone(), snapshot))
                })
                .collect::<std::collections::HashMap<_, _>>();
            self.state
                .write()
                .expect("state lock poisoned")
                .plugin_graphs_by_track
                .extend(snapshots);
            let mut connectable = self.state.write().expect("state lock poisoned");
            for (track_name, graph) in graphs {
                let snapshot = Self::plugin_graph_snapshot_from_json(
                    Some(graph),
                    &lv2_plugins,
                    &vst3_plugins,
                    &clap_plugins,
                    &au_plugins,
                );
                let id_to_index: std::collections::HashMap<usize, usize> = snapshot
                    .0
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let index_to_id: std::collections::HashMap<usize, usize> =
                    id_to_index.iter().map(|(&id, &idx)| (idx, id)).collect();
                let conns = Self::connectable_connections_from_json(
                    &graph["connectable_connections"],
                    &index_to_id,
                );
                if !conns.is_empty() {
                    connectable
                        .connectable_connections_by_track
                        .insert(track_name.clone(), conns);
                }
                let controllers = Self::visible_controllers_from_json(
                    &graph["visible_controllers"],
                    &index_to_id,
                );
                if !controllers.is_empty() {
                    connectable
                        .plugin_graph_visible_controllers
                        .insert(track_name.clone(), controllers);
                }
                let positions =
                    Self::plugin_positions_from_json(&graph["plugin_positions"], &index_to_id);
                if !positions.is_empty() {
                    connectable
                        .plugin_graph_plugin_positions
                        .insert(track_name.clone(), positions);
                }
            }
        }
        #[cfg(not(unix))]
        if let Some(graphs) = session.get("graphs").and_then(Value::as_object) {
            let (vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (state.vst3_plugins.clone(), state.clap_plugins.clone())
            };
            let snapshots = graphs
                .iter()
                .filter_map(|(track_name, graph)| {
                    let snapshot = Self::plugin_graph_snapshot_from_json(
                        Some(graph),
                        &vst3_plugins,
                        &clap_plugins,
                    );
                    (!snapshot.0.is_empty() || !snapshot.1.is_empty())
                        .then(|| (track_name.clone(), snapshot))
                })
                .collect::<std::collections::HashMap<_, _>>();
            self.state
                .write()
                .expect("state lock poisoned")
                .plugin_graphs_by_track
                .extend(snapshots);
            let mut connectable = self.state.write().expect("state lock poisoned");
            for (track_name, graph) in graphs {
                let snapshot = Self::plugin_graph_snapshot_from_json(
                    Some(graph),
                    &vst3_plugins,
                    &clap_plugins,
                );
                let id_to_index: std::collections::HashMap<usize, usize> = snapshot
                    .0
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let index_to_id: std::collections::HashMap<usize, usize> =
                    id_to_index.iter().map(|(&id, &idx)| (idx, id)).collect();
                let conns = Self::connectable_connections_from_json(
                    &graph["connectable_connections"],
                    &index_to_id,
                );
                if !conns.is_empty() {
                    connectable
                        .connectable_connections_by_track
                        .insert(track_name.clone(), conns);
                }
                let controllers = Self::visible_controllers_from_json(
                    &graph["visible_controllers"],
                    &index_to_id,
                );
                if !controllers.is_empty() {
                    connectable
                        .plugin_graph_visible_controllers
                        .insert(track_name.clone(), controllers);
                }
                let positions =
                    Self::plugin_positions_from_json(&graph["plugin_positions"], &index_to_id);
                if !positions.is_empty() {
                    connectable
                        .plugin_graph_plugin_positions
                        .insert(track_name.clone(), positions);
                }
            }
        }
        if let Some(global_ml) = session.get("midi_learn_global").and_then(Value::as_object) {
            if let Ok(binding) =
                serde_json::from_value::<Option<maolan_engine::message::MidiLearnBinding>>(
                    global_ml.get("play_pause").cloned().unwrap_or(Value::Null),
                )
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::PlayPause,
                    binding,
                });
            }
            if let Ok(binding) = serde_json::from_value::<
                Option<maolan_engine::message::MidiLearnBinding>,
            >(global_ml.get("stop").cloned().unwrap_or(Value::Null))
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::Stop,
                    binding,
                });
            }
            if let Ok(binding) =
                serde_json::from_value::<Option<maolan_engine::message::MidiLearnBinding>>(
                    global_ml
                        .get("record_toggle")
                        .cloned()
                        .unwrap_or(Value::Null),
                )
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::RecordToggle,
                    binding,
                });
            }
        }
        if let Some(session_ml) = session.get("midi_learn_session").and_then(Value::as_object) {
            if let Some(slots) = session_ml.get("slots").and_then(Value::as_object) {
                for (track_name, scenes) in slots {
                    if let Some(scenes) = scenes.as_object() {
                        for (scene_index, binding) in scenes {
                            if let Ok(scene_index) = scene_index.parse::<usize>()
                                && let Ok(Some(binding)) =
                                    serde_json::from_value::<
                                        Option<maolan_engine::message::MidiLearnBinding>,
                                    >(binding.clone())
                            {
                                restore_actions.push(Action::SetSessionMidiLearnBinding {
                                    target: maolan_engine::message::SessionMidiLearnTarget::Slot {
                                        track_name: track_name.clone(),
                                        scene_index,
                                    },
                                    binding: Some(binding),
                                });
                            }
                        }
                    }
                }
            }
            if let Some(scenes) = session_ml.get("scenes").and_then(Value::as_object) {
                for (scene_index, binding) in scenes {
                    if let Ok(scene_index) = scene_index.parse::<usize>()
                        && let Ok(Some(binding)) = serde_json::from_value::<
                            Option<maolan_engine::message::MidiLearnBinding>,
                        >(binding.clone())
                    {
                        restore_actions.push(Action::SetSessionMidiLearnBinding {
                            target: maolan_engine::message::SessionMidiLearnTarget::Scene(
                                scene_index,
                            ),
                            binding: Some(binding),
                        });
                    }
                }
            }
            if let Some(stop_track) = session_ml.get("stop_track").and_then(Value::as_object) {
                for (track_name, binding) in stop_track {
                    if let Ok(Some(binding)) = serde_json::from_value::<
                        Option<maolan_engine::message::MidiLearnBinding>,
                    >(binding.clone())
                    {
                        restore_actions.push(Action::SetSessionMidiLearnBinding {
                            target: maolan_engine::message::SessionMidiLearnTarget::StopTrack(
                                track_name.clone(),
                            ),
                            binding: Some(binding),
                        });
                    }
                }
            }
            if let Some(binding) = session_ml.get("stop_all").cloned()
                && let Ok(Some(binding)) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(binding)
            {
                restore_actions.push(Action::SetSessionMidiLearnBinding {
                    target: maolan_engine::message::SessionMidiLearnTarget::StopAll,
                    binding: Some(binding),
                });
            }
        }
        if let Some(metadata) = session.get("metadata").and_then(Value::as_object) {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session_author = metadata
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.session_album = metadata
                .get("album")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.session_year = metadata
                .get("year")
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
                .or_else(|| {
                    metadata
                        .get("year")
                        .and_then(Value::as_str)
                        .and_then(|s| s.trim().parse::<u64>().ok().map(|v| v.to_string()))
                })
                .unwrap_or_default();
            state.session_track_number = metadata
                .get("track_number")
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
                .or_else(|| {
                    metadata
                        .get("track_number")
                        .and_then(Value::as_str)
                        .and_then(|s| s.trim().parse::<u64>().ok().map(|v| v.to_string()))
                })
                .unwrap_or_default();
            state.session_genre = metadata
                .get("genre")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.piano_scale_root = metadata
                .get("scale_root")
                .and_then(Value::as_str)
                .and_then(crate::message::PianoScaleRoot::from_label)
                .unwrap_or(crate::message::PianoScaleRoot::C);
            state.piano_scale = metadata
                .get("scale_mode")
                .and_then(Value::as_str)
                .and_then(crate::message::PianoScale::from_label)
                .unwrap_or(crate::message::PianoScale::Major);
            state.piano_scale_chord_selection =
                crate::message::PianoScaleChordSelection::Scale(state.piano_scale);
        }
        if let Some(export) = session.get("export").and_then(Value::as_object) {
            self.transfer.export_sample_rate_hz = export
                .get("sample_rate_hz")
                .and_then(Value::as_u64)
                .map(|v| v.max(1) as u32)
                .unwrap_or(self.transfer.export_sample_rate_hz);
            self.transfer.export_format_wav = export
                .get("format_wav")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_wav);
            self.transfer.export_format_flac = export
                .get("format_flac")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_flac);
            self.transfer.export_format_mp3 = export
                .get("format_mp3")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_mp3);
            self.transfer.export_format_ogg = export
                .get("format_ogg")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_ogg);
            self.transfer.export_bit_depth =
                Self::export_bit_depth_from_json(export.get("bit_depth"));
            self.transfer.export_dither = Self::export_dither_from_json(export.get("dither"));
            self.transfer.export_render_mode =
                Self::export_render_mode_from_json(export.get("render_mode"));
            self.transfer.export_hw_out_ports = export
                .get("hw_out_ports")
                .and_then(Value::as_array)
                .map(|ports| {
                    ports
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|port| port as usize)
                        .collect()
                })
                .unwrap_or_else(|| TransferState::default_hw_out_ports(&self.state));
            self.transfer.export_realtime_fallback = export
                .get("realtime_fallback")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_realtime_fallback);
            self.transfer.export_normalize = export
                .get("normalize")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_normalize);
            self.transfer.export_normalize_mode =
                Self::export_normalize_mode_from_json(export.get("normalize_mode"));
            self.transfer.export_normalize_dbfs_input = export
                .get("normalize_dbfs_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_dbfs_input)
                .to_string();
            self.transfer.export_normalize_lufs_input = export
                .get("normalize_lufs_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_lufs_input)
                .to_string();
            self.transfer.export_normalize_dbtp_input = export
                .get("normalize_dbtp_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_dbtp_input)
                .to_string();
            self.transfer.export_normalize_tp_limiter = export
                .get("normalize_tp_limiter")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_normalize_tp_limiter);
            self.transfer.export_master_limiter = export
                .get("master_limiter")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_master_limiter);
            self.transfer.export_master_limiter_ceiling_input = export
                .get("master_limiter_ceiling_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_master_limiter_ceiling_input)
                .to_string();
        } else {
            self.transfer.export_hw_out_ports = TransferState::default_hw_out_ports(&self.state);
        }
        self.transfer.normalize_hw_out_ports(&self.state);

        let transport = session.get("transport").ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "No 'transport' in session")
        })?;
        let parse_range = |key: &str| -> std::io::Result<Option<(usize, usize)>> {
            let value = transport.get(key).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("No 'transport.{key}' in session"),
                )
            })?;
            if value.is_null() {
                return Ok(None);
            }
            let arr = value.as_array().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' is not an array or null"),
                )
            })?;
            if arr.len() != 2 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' must have exactly 2 items"),
                ));
            }
            let start = arr[0].as_u64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}[0]' is not an unsigned integer"),
                )
            })? as usize;
            let end = arr[1].as_u64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}[1]' is not an unsigned integer"),
                )
            })? as usize;
            if end <= start {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' must satisfy end > start"),
                ));
            }
            Ok(Some((start, end)))
        };
        let parse_enabled = |key: &str| -> std::io::Result<bool> {
            transport.get(key).and_then(Value::as_bool).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("No boolean 'transport.{key}' in session"),
                )
            })
        };

        let loaded_loop_range = parse_range("loop_range_samples")?;
        let loaded_session_range = if transport.get("session_range_samples").is_some() {
            parse_range("session_range_samples")?
        } else {
            None
        };
        let loaded_loop_enabled = parse_enabled("loop_enabled")?;
        let loaded_punch_range = parse_range("punch_range_samples")?;
        let loaded_punch_enabled = parse_enabled("punch_enabled")?;
        // Sessions saved before the metronome toggle existed in the transport
        // section have no such key; default to off.
        let loaded_metronome_enabled = transport
            .get("metronome_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let loaded_sample_rate_hz = transport
            .get("sample_rate_hz")
            .and_then(Value::as_i64)
            .map(|v| v.max(1) as i32);
        let loaded_period_frames = transport
            .get("period_frames")
            .and_then(Value::as_u64)
            .map(|v| v.max(1) as usize);

        self.transport.loop_range_samples = loaded_loop_range;
        self.transport.session_range_samples = loaded_session_range;
        self.transport.loop_enabled = loaded_loop_enabled;
        self.transport.punch_range_samples = loaded_punch_range;
        self.transport.punch_enabled = loaded_punch_enabled;
        self.transport.metronome_enabled = loaded_metronome_enabled;
        if let Some(v) = loaded_period_frames {
            self.state
                .write()
                .expect("state lock poisoned")
                .oss_period_frames = v;
        }
        let loaded_hw_out_level = transport
            .get("hw_out_level")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-90.0, 20.0))
            .unwrap_or(0.0);
        let loaded_hw_out_balance = transport
            .get("hw_out_balance")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-1.0, 1.0))
            .unwrap_or(0.0);

        restore_actions.push(Action::SetLoopRange(loaded_loop_range));
        restore_actions.push(Action::SetLoopEnabled(loaded_loop_enabled));
        restore_actions.push(Action::SetPunchRange(loaded_punch_range));
        restore_actions.push(Action::SetPunchEnabled(loaded_punch_enabled));
        restore_actions.push(Action::SetMetronomeEnabled(loaded_metronome_enabled));
        restore_actions.push(Action::TrackLevel(
            "hw:out".to_string(),
            loaded_hw_out_level,
        ));
        restore_actions.push(Action::TrackBalance(
            "hw:out".to_string(),
            loaded_hw_out_balance,
        ));

        if let Some(session_rate_hz) = loaded_sample_rate_hz {
            let (hw_loaded, hw_rate_hz) = {
                let st = self.state.read().expect("state lock poisoned");
                (st.hw_loaded, st.hw_sample_rate_hz.max(1))
            };
            if hw_loaded && hw_rate_hz != session_rate_hz {
                warnings.push(format!(
                    "Session sample rate is {} Hz, hardware is {} Hz",
                    session_rate_hz, hw_rate_hz
                ));
            }
        }

        let loaded_tempo = transport
            .get("tempo")
            .and_then(Value::as_f64)
            .unwrap_or(120.0) as f32;
        let loaded_num = transport
            .get("time_signature_num")
            .and_then(Value::as_u64)
            .map(|n| n.clamp(1, 16) as u8)
            .unwrap_or(4);
        let loaded_denom = match transport
            .get("time_signature_denom")
            .and_then(Value::as_u64)
            .unwrap_or(4)
        {
            2 => 2,
            4 => 4,
            8 => 8,
            16 => 16,
            _ => 4,
        };
        let loaded_musical_key = Self::musical_key_from_json(transport.get("musical_key"));
        let mut loaded_tempo_points = transport
            .get("tempo_points")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let sample = entry.get("sample")?.as_u64()? as usize;
                        let bpm = entry.get("bpm")?.as_f64()? as f32;
                        Some(crate::state::TempoPoint {
                            sample,
                            bpm: bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut loaded_time_signature_points = transport
            .get("time_signature_points")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let sample = entry.get("sample")?.as_u64()? as usize;
                        let numerator = entry.get("numerator")?.as_u64()?.clamp(1, 16) as u8;
                        let denominator = match entry.get("denominator")?.as_u64()? {
                            2 => 2,
                            4 => 4,
                            8 => 8,
                            16 => 16,
                            _ => return None,
                        };
                        Some(crate::state::TimeSignaturePoint {
                            sample,
                            numerator,
                            denominator,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if loaded_tempo_points.is_empty() {
            loaded_tempo_points.push(crate::state::TempoPoint {
                sample: 0,
                bpm: loaded_tempo,
            });
        }
        if loaded_time_signature_points.is_empty() {
            loaded_time_signature_points.push(crate::state::TimeSignaturePoint {
                sample: 0,
                numerator: loaded_num,
                denominator: loaded_denom,
            });
        }
        loaded_tempo_points.sort_unstable_by_key(|p| p.sample);
        loaded_time_signature_points.sort_unstable_by_key(|p| p.sample);
        if loaded_tempo_points
            .first()
            .is_some_and(|first| first.sample != 0)
        {
            loaded_tempo_points.insert(
                0,
                crate::state::TempoPoint {
                    sample: 0,
                    bpm: loaded_tempo,
                },
            );
        }
        if loaded_time_signature_points
            .first()
            .is_some_and(|first| first.sample != 0)
        {
            loaded_time_signature_points.insert(
                0,
                crate::state::TimeSignaturePoint {
                    sample: 0,
                    numerator: loaded_num,
                    denominator: loaded_denom,
                },
            );
        }
        self.timing.tempo_input = format!("{:.2}", loaded_tempo);
        self.timing.time_signature_num_input = loaded_num.to_string();
        self.timing.time_signature_denom_input = loaded_denom.to_string();
        self.timing.last_sent_tempo_bpm = Some(loaded_tempo as f64);
        self.timing.last_sent_time_signature = Some((loaded_num as u16, loaded_denom as u16));
        restore_actions.push(Action::SetTempo(loaded_tempo as f64));
        restore_actions.push(Action::SetTimeSignature {
            numerator: loaded_num as u16,
            denominator: loaded_denom as u16,
        });
        restore_actions.push(Action::SetTempoMap {
            tempo_points: loaded_tempo_points
                .iter()
                .map(|p| maolan_engine::message::TempoPoint {
                    sample: p.sample,
                    bpm: p.bpm as f64,
                })
                .collect(),
            time_signature_points: loaded_time_signature_points
                .iter()
                .map(|p| maolan_engine::message::TimeSignaturePoint {
                    sample: p.sample,
                    numerator: p.numerator as u16,
                    denominator: p.denominator as u16,
                })
                .collect(),
        });
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.tempo = loaded_tempo;
            state.time_signature_num = loaded_num;
            state.time_signature_denom = loaded_denom;
            state.musical_key = loaded_musical_key;
            state.tempo_points = loaded_tempo_points;
            state.time_signature_points = loaded_time_signature_points;
            state.hw_out_level = loaded_hw_out_level;
            state.hw_out_balance = loaded_hw_out_balance;
        }

        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.pending_track_positions.clear();
            state.pending_track_heights.clear();
            state.pending_track_folder_state.clear();
            state.pending_track_automation.clear();

            let tracks_width = session["ui"]["tracks_width"].as_f64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No 'ui.tracks_width' in session",
                )
            })?;
            let mixer_height = session["ui"]["mixer_height"].as_f64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No 'ui.mixer_height' in session",
                )
            })?;
            state.tracks_width = Length::Fixed(tracks_width as f32);
            state.mixer_height = Length::Fixed(mixer_height as f32);
        }
        self.ui.zoom_visible_bars = session["ui"]["zoom_visible_bars"]
            .as_f64()
            .map(|zoom| {
                (zoom as f32).clamp(
                    crate::gui::MIN_ZOOM_VISIBLE_BARS,
                    crate::gui::MAX_ZOOM_VISIBLE_BARS,
                )
            })
            .unwrap_or(self.ui.zoom_visible_bars);
        if let Some(_mode) = session["ui"]["snap_mode"].as_str()
            && let Ok(mode) = serde_json::from_value::<crate::message::SnapMode>(
                session["ui"]["snap_mode"].clone(),
            )
        {
            self.timing.snap_mode = mode;
        }
        if let Some(_mode) = session["ui"]["midi_snap_mode"].as_str()
            && let Ok(mode) = serde_json::from_value::<crate::message::SnapMode>(
                session["ui"]["midi_snap_mode"].clone(),
            )
        {
            self.timing.midi_snap_mode = mode;
        }
        if let Some(modulators) = session.get("modulators") {
            self.modulators =
                serde_json::from_value::<Vec<crate::state::Modulator>>(modulators.clone())
                    .unwrap_or_default();
        }
        {
            let unused_audio: Vec<crate::state::AudioClip> = session
                .get("unused_audio_clips")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let unused_midi: Vec<crate::state::MIDIClip> = session
                .get("unused_midi_clips")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let mut state = self.state.write().expect("state lock poisoned");
            state.unused_audio_clips = unused_audio;
            state.unused_midi_clips = unused_midi;
        }
        // Session files list tracks in display order, which can place folder
        // children before their parent folder. TrackSetParent is rejected when
        // the parent does not exist yet, so parenting actions are collected
        // here and queued after every AddTrack below.
        let mut deferred_parent_actions: Vec<Action> = Vec::new();
        if let Some(arr) = session["tracks"].as_array() {
            for track in arr {
                let name = {
                    if let Some(value) = track["name"].as_str() {
                        value.to_string()
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'name' in track",
                        ));
                    }
                };

                if let (Some(x), Some(y)) = (
                    track["position"]["x"].as_f64(),
                    track["position"]["y"].as_f64(),
                ) {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_positions
                        .insert(name.clone(), Point::new(x as f32, y as f32));
                }

                if let Some(height) = track["height"].as_f64() {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_heights
                        .insert(name.clone(), height as f32);
                }

                if let Some(lanes_value) = track.get("automation_lanes")
                    && let Ok(lanes) = serde_json::from_value::<
                        Vec<crate::state::TrackAutomationLane>,
                    >(lanes_value.clone())
                {
                    let mode = track
                        .get("automation_mode")
                        .and_then(|value| {
                            serde_json::from_value::<crate::message::TrackAutomationMode>(
                                value.clone(),
                            )
                            .ok()
                        })
                        .unwrap_or(crate::message::TrackAutomationMode::Read);
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_automation
                        .insert(name.clone(), (lanes, mode));
                    restore_actions.push(Action::SetTrackAutomationLanes {
                        track_name: name.clone(),
                        lanes: lanes_value.clone(),
                        mode: mode.into(),
                    });
                }

                let audio_ins = {
                    if let Some(value) = track["audio"]["ins"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'audio_ins' in track",
                        ));
                    }
                };
                let midi_ins = {
                    if let Some(value) = track["midi"]["ins"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'midi_ins' in track",
                        ));
                    }
                };
                let audio_outs = {
                    if let Some(value) = track["audio"]["outs"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'audio_outs' in track",
                        ));
                    }
                };
                let midi_outs = {
                    if let Some(value) = track["midi"]["outs"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'midi_outs' in track",
                        ));
                    }
                };
                let primary_audio_ins = track
                    .get("primary_audio_ins")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as usize)
                    .unwrap_or(audio_ins);
                let primary_audio_outs = track
                    .get("primary_audio_outs")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as usize)
                    .unwrap_or(audio_outs);
                let folder = track
                    .get("is_folder")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                let mixosc_addr = track
                    .get("mixosc_addr")
                    .and_then(|value| value.as_str())
                    .map(String::from);
                restore_actions.push(Action::AddTrack {
                    name: name.clone(),
                    audio_ins: primary_audio_ins.min(audio_ins),
                    audio_outs: primary_audio_outs.min(audio_outs),
                    midi_ins,
                    midi_outs,
                    folder,
                    mixosc_addr,
                });
                for _ in primary_audio_ins.min(audio_ins)..audio_ins {
                    restore_actions.push(Action::TrackAddAudioInput(name.clone()));
                }
                for _ in primary_audio_outs.min(audio_outs)..audio_outs {
                    restore_actions.push(Action::TrackAddAudioOutput(name.clone()));
                }
                if let Ok(mpe_state) = serde_json::from_value::<maolan_engine::midi::mpe::MpeState>(
                    track["mpe_state"].clone(),
                ) {
                    Self::push_mpe_restore_actions(&name, &mpe_state, &mut restore_actions);
                }
                if let Some(value) = track["level"].as_f64()
                    && value.is_finite()
                {
                    restore_actions.push(Action::TrackLevel(name.clone(), value as f32));
                }
                if let Some(value) = track["balance"].as_f64()
                    && value.is_finite()
                {
                    restore_actions.push(Action::TrackBalance(name.clone(), value as f32));
                }
                if let Some(value) = track["armed"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleArm(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'armed' is not boolean",
                    ));
                }
                if let Some(value) = track["muted"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleMute(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'muted' is not boolean",
                    ));
                }
                if let Some(value) = track["soloed"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleSolo(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'soloed' is not boolean",
                    ));
                }
                {
                    let is_folder = track
                        .get("is_folder")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let folder_open = track
                        .get("folder_open")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let parent_track = track
                        .get("parent_track")
                        .and_then(Value::as_str)
                        .map(String::from);
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_folder_state
                        .insert(name.clone(), (is_folder, folder_open, parent_track.clone()));
                    if is_folder {
                        restore_actions.push(Action::TrackSetFolder {
                            track_name: name.clone(),
                            is_folder: true,
                        });
                    }
                    if let Some(ref parent) = parent_track {
                        deferred_parent_actions.push(Action::TrackSetParent {
                            track_name: name.clone(),
                            parent_name: Some(parent.clone()),
                        });
                    }
                }
                if track
                    .get("phase_inverted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    restore_actions.push(Action::TrackTogglePhase(name.clone()));
                }
                if let Some(values) = track["input_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if value.as_bool().unwrap_or(false) {
                            restore_actions.push(Action::TrackToggleInputMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                } else if let Some(value) = track["input_monitor"].as_bool() {
                    // legacy per-track boolean
                    if value {
                        restore_actions.push(Action::TrackToggleInputMonitor {
                            track_name: name.clone(),
                            lane: 0,
                        });
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'input_monitor' is not a boolean or array",
                    ));
                }
                if let Some(values) = track["disk_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if !value.as_bool().unwrap_or(true) {
                            restore_actions.push(Action::TrackToggleDiskMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                } else if let Some(value) = track["disk_monitor"].as_bool() {
                    // legacy per-track boolean
                    if !value {
                        restore_actions.push(Action::TrackToggleDiskMonitor {
                            track_name: name.clone(),
                            lane: 0,
                        });
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'disk_monitor' is not a boolean or array",
                    ));
                }
                if let Some(values) = track["midi_input_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if value.as_bool().unwrap_or(false) {
                            restore_actions.push(Action::TrackToggleMidiInputMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                }
                if let Some(values) = track["midi_disk_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if !value.as_bool().unwrap_or(true) {
                            restore_actions.push(Action::TrackToggleMidiDiskMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                }
                if let Some(value) = track.get("midi_lane_channels")
                    && let Ok(channels) = serde_json::from_value::<Vec<Option<u8>>>(value.clone())
                {
                    for (lane, channel) in channels.into_iter().enumerate() {
                        restore_actions.push(Action::TrackSetMidiLaneChannel {
                            track_name: name.clone(),
                            lane,
                            channel,
                        });
                    }
                }
                if let Some(value) = track["midi"].get("editor_view_mode")
                    && let Ok(mode) =
                        serde_json::from_value::<crate::message::MidiEditorViewMode>(value.clone())
                {
                    self.pending
                        .pending_track_midi_editor_view_mode
                        .insert(name.clone(), mode);
                }
                if track["frozen"].as_bool().unwrap_or(false) {
                    frozen_tracks.push(name.clone());
                }
                if track["is_master"].as_bool().unwrap_or(false) {
                    restore_actions.push(Action::TrackToggleMaster(name.clone()));
                }
                if let Some(color_obj) = track["color"].as_object()
                    && let (Some(r), Some(g), Some(b), Some(a)) = (
                        color_obj.get("r").and_then(|v| v.as_f64()),
                        color_obj.get("g").and_then(|v| v.as_f64()),
                        color_obj.get("b").and_then(|v| v.as_f64()),
                        color_obj.get("a").and_then(|v| v.as_f64()),
                    )
                {
                    restore_actions.push(Action::TrackSetColor {
                        track_name: name.clone(),
                        color: Some(maolan_engine::message::TrackColor {
                            r: r as f32,
                            g: g as f32,
                            b: b as f32,
                            a: a as f32,
                        }),
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_volume"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Volume,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_balance"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Balance,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_mute"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Mute,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_solo"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Solo,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_arm"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Arm,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_input_monitor"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::InputMonitor,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_disk_monitor"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::DiskMonitor,
                        binding,
                    });
                }
                let frozen_audio_backup: Vec<crate::state::AudioClip> =
                    serde_json::from_value(track["frozen_audio_backup"].clone())
                        .unwrap_or_default();
                let frozen_midi_backup: Vec<crate::state::MIDIClip> =
                    serde_json::from_value(track["frozen_midi_backup"].clone()).unwrap_or_default();
                let frozen_render_clip =
                    track["frozen_render_clip"].as_str().map(|s| s.to_string());
                if !frozen_audio_backup.is_empty()
                    || !frozen_midi_backup.is_empty()
                    || frozen_render_clip.is_some()
                {
                    self.pending.pending_track_freeze_restore.insert(
                        name.clone(),
                        (frozen_audio_backup, frozen_midi_backup, frozen_render_clip),
                    );
                }

                if let Some(audio_clips) = track["audio"]["clips"].as_array() {
                    for clip in audio_clips {
                        let clip_name = clip["name"].as_str().unwrap_or("").to_string();
                        let start = clip["start"].as_u64().unwrap_or(0) as usize;
                        let length = clip["length"].as_u64().unwrap_or(0) as usize;
                        let offset = clip["offset"].as_u64().unwrap_or(0) as usize;
                        let input_channel = clip["input_channel"].as_u64().unwrap_or(0) as usize;
                        let muted = clip["muted"].as_bool().unwrap_or(false);
                        let peaks_file = clip["peaks_file"].as_str().map(|s| s.to_string());
                        let fade_enabled = clip["fade_enabled"].as_bool().unwrap_or(true);
                        let fade_in_samples = clamp_fade_samples(
                            fade_enabled,
                            clip["fade_in_samples"]
                                .as_u64()
                                .unwrap_or(DEFAULT_FADE_SAMPLES as u64)
                                as usize,
                        );
                        let fade_out_samples = clamp_fade_samples(
                            fade_enabled,
                            clip["fade_out_samples"]
                                .as_u64()
                                .unwrap_or(DEFAULT_FADE_SAMPLES as u64)
                                as usize,
                        );

                        if clip_name.trim().is_empty() {
                            warnings.push(format!(
                                "Track '{}' has an audio clip with empty name",
                                name
                            ));
                        }
                        if length == 0 {
                            warnings.push(format!(
                                "Audio clip '{}' on track '{}' has zero length",
                                clip_name, name
                            ));
                        }
                        if clip_name.to_ascii_lowercase().ends_with(".wav") {
                            let wav_path = session_root.join(&clip_name);
                            if !wav_path.exists() {
                                warnings.push(format!(
                                    "Missing WAV file for clip '{}': {}",
                                    clip_name,
                                    wav_path.display()
                                ));
                            } else if !wav_path.is_file() {
                                warnings.push(format!(
                                    "WAV clip path is not a file '{}': {}",
                                    clip_name,
                                    wav_path.display()
                                ));
                            }

                            if let Some(peaks_rel) = peaks_file.as_ref() {
                                let peaks_path = session_root.join(peaks_rel);
                                if Self::peak_cache_is_fresh(&wav_path, &clip_name, &peaks_path) {
                                    let key = Self::audio_clip_key(
                                        &name, &clip_name, start, length, offset,
                                    );
                                    self.pending.pending_peak_file_loads.insert(key, peaks_path);
                                }
                            }
                            if let Some(saved_source_len) = clip
                                .get("source_length_samples")
                                .and_then(Value::as_u64)
                                .map(|v| v as usize)
                                && saved_source_len > 0
                            {
                                let key =
                                    Self::audio_clip_key(&name, &clip_name, start, length, offset);
                                self.pending
                                    .pending_source_lengths
                                    .insert(key, saved_source_len);
                            }
                        }

                        if clip
                            .get("grouped_clips")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|children| !children.is_empty())
                            && let Ok(mut grouped_clip) =
                                serde_json::from_value::<crate::state::AudioClip>(clip.clone())
                        {
                            grouped_clip.ensure_id();
                            restore_actions.push(Action::AddGroupedClip {
                                track_name: name.clone(),
                                kind: Kind::Audio,
                                audio_clip: Some(Self::audio_clip_to_data(&grouped_clip)),
                                midi_clip: None,
                            });
                            continue;
                        }

                        let clip_id = clip["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(crate::state::generate_clip_id);
                        restore_actions.push(Action::AddClip {
                            clip_id,
                            name: clip_name,
                            track_name: name.clone(),
                            start,
                            length,
                            offset,
                            input_channel,
                            muted,
                            reversed: false,
                            groove: clip
                                .get("groove")
                                .and_then(|value| serde_json::from_value(value.clone()).ok()),
                            gain_db: 0.0,
                            peaks_file: peaks_file.clone(),
                            kind: Kind::Audio,
                            fade_enabled,
                            fade_in_samples,
                            fade_out_samples,
                            source_name: clip["pitch_correction_source_name"]
                                .as_str()
                                .map(str::to_string),
                            source_offset: clip["pitch_correction_source_offset"]
                                .as_u64()
                                .map(|v| v as usize),
                            source_length: clip["pitch_correction_source_length"]
                                .as_u64()
                                .map(|v| v as usize),
                            preview_name: clip["pitch_correction_preview_name"]
                                .as_str()
                                .map(str::to_string),
                            pitch_correction_points: clip["pitch_correction_points"]
                                .as_array()
                                .map(|points| {
                                    points
                                        .iter()
                                        .map(|point| {
                                            maolan_engine::message::PitchCorrectionPointData {
                                                start_sample: point["start_sample"]
                                                    .as_u64()
                                                    .unwrap_or(0)
                                                    as usize,
                                                length_samples: point["length_samples"]
                                                    .as_u64()
                                                    .unwrap_or(0)
                                                    as usize,
                                                detected_midi_pitch: point["detected_midi_pitch"]
                                                    .as_f64()
                                                    .unwrap_or(0.0)
                                                    as f32,
                                                target_midi_pitch: point["target_midi_pitch"]
                                                    .as_f64()
                                                    .unwrap_or(0.0)
                                                    as f32,
                                                clarity: point["clarity"].as_f64().unwrap_or(0.0)
                                                    as f32,
                                            }
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                            pitch_correction_frame_likeness:
                                clip["pitch_correction_frame_likeness"]
                                    .as_f64()
                                    .map(|v| v as f32),
                            pitch_correction_inertia_ms: clip["pitch_correction_inertia_ms"]
                                .as_u64()
                                .map(|v| v as u16),
                            pitch_correction_formant_compensation:
                                clip["pitch_correction_formant_compensation"].as_bool(),
                            pitch_correction_detector: match clip["pitch_correction_detector"]
                                .as_str()
                            {
                                Some("neural") => {
                                    maolan_engine::message::PitchCorrectionDetector::Neural
                                }
                                _ => Default::default(),
                            },
                            pitch_correction_mode: match clip["pitch_correction_mode"].as_str() {
                                Some("resynth") => {
                                    maolan_engine::message::PitchCorrectionMode::Resynth
                                }
                                _ => Default::default(),
                            },
                            plugin_graph_json: clip
                                .get("plugin_graph_json")
                                .filter(|value| !value.is_null())
                                .cloned()
                                .or_else(|| {
                                    Some(Self::default_clip_plugin_graph_json(
                                        audio_ins, audio_outs,
                                    ))
                                }),
                        });
                    }
                }

                if let Some(midi_clips) = track["midi"]["clips"].as_array() {
                    for clip in midi_clips {
                        let clip_name = clip["name"].as_str().unwrap_or("").to_string();
                        let start = clip["start"].as_u64().unwrap_or(0) as usize;
                        let length = clip["length"].as_u64().unwrap_or(0) as usize;
                        let offset = clip["offset"].as_u64().unwrap_or(0) as usize;
                        let input_channel = clip["input_channel"].as_u64().unwrap_or(0) as usize;
                        let muted = clip["muted"].as_bool().unwrap_or(false);

                        if clip_name.trim().is_empty() {
                            warnings
                                .push(format!("Track '{}' has a MIDI clip with empty name", name));
                        }
                        if length == 0 {
                            warnings.push(format!(
                                "MIDI clip '{}' on track '{}' has zero length",
                                clip_name, name
                            ));
                        }
                        if clip_name.to_ascii_lowercase().ends_with(".mid")
                            || clip_name.to_ascii_lowercase().ends_with(".midi")
                        {
                            let mid_path = session_root.join(&clip_name);
                            if !mid_path.exists() {
                                warnings.push(format!(
                                    "Missing MIDI file for clip '{}': {}",
                                    clip_name,
                                    mid_path.display()
                                ));
                            } else if !mid_path.is_file() {
                                warnings.push(format!(
                                    "MIDI clip path is not a file '{}': {}",
                                    clip_name,
                                    mid_path.display()
                                ));
                            }
                        }

                        if clip
                            .get("grouped_clips")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|children| !children.is_empty())
                            && let Ok(mut grouped_clip) =
                                serde_json::from_value::<crate::state::MIDIClip>(clip.clone())
                        {
                            grouped_clip.ensure_id();
                            restore_actions.push(Action::AddGroupedClip {
                                track_name: name.clone(),
                                kind: Kind::MIDI,
                                audio_clip: None,
                                midi_clip: Some(Self::midi_clip_to_data(&grouped_clip)),
                            });
                            continue;
                        }

                        let clip_id = clip["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(crate::state::generate_clip_id);
                        restore_actions.push(Action::AddClip {
                            clip_id,
                            name: clip_name,
                            track_name: name.clone(),
                            start,
                            length,
                            offset,
                            input_channel,
                            muted,
                            reversed: false,
                            groove: clip
                                .get("groove")
                                .and_then(|value| serde_json::from_value(value.clone()).ok()),
                            gain_db: 0.0,
                            peaks_file: None,
                            kind: Kind::MIDI,
                            fade_enabled: true,
                            fade_in_samples: DEFAULT_FADE_SAMPLES,
                            fade_out_samples: DEFAULT_FADE_SAMPLES,
                            source_name: None,
                            source_offset: None,
                            source_length: None,
                            preview_name: None,
                            pitch_correction_points: vec![],
                            pitch_correction_frame_likeness: None,
                            pitch_correction_inertia_ms: None,
                            pitch_correction_formant_compensation: None,
                            pitch_correction_detector: match clip
                                .get("pitch_correction_detector")
                                .and_then(|v| v.as_str())
                            {
                                Some("neural") => {
                                    maolan_engine::message::PitchCorrectionDetector::Neural
                                }
                                _ => Default::default(),
                            },
                            pitch_correction_mode: match clip
                                .get("pitch_correction_mode")
                                .and_then(Value::as_str)
                            {
                                Some("resynth") => {
                                    maolan_engine::message::PitchCorrectionMode::Resynth
                                }
                                _ => Default::default(),
                            },
                            plugin_graph_json: None,
                        });
                    }
                }
            }
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "'tracks' is not an array",
            ));
        }
        restore_actions.append(&mut deferred_parent_actions);

        let iodelay_enabled = session["iodelay"]["enabled"].as_bool().unwrap_or(false);
        restore_actions.push(Action::IoDelayConfigure {
            enabled: iodelay_enabled,
            gain: session["iodelay"]["gain"].as_f64().unwrap_or(1.0) as f32,
        });
        if iodelay_enabled {
            let gain = session["iodelay"]["gain"].as_f64().unwrap_or(1.0) as f32;
            let mut measurement_ids = session["iodelay"]["measurements"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|measurement| measurement["id"].as_u64())
                .collect::<Vec<_>>();
            if measurement_ids.is_empty()
                && session["iodelay"]["measurement_added"]
                    .as_bool()
                    .unwrap_or(false)
            {
                measurement_ids.push(0);
            }
            measurement_ids.sort_unstable();
            measurement_ids.dedup();
            restore_actions.extend(measurement_ids.into_iter().map(|measurement_id| {
                Action::IoDelayAddMeasurement {
                    measurement_id,
                    gain,
                }
            }));
        }
        if let Some(connections_value) = session.get("connections") {
            match serde_json::from_value::<Vec<Connection>>(connections_value.clone()) {
                Ok(saved_connections) => {
                    for conn in saved_connections {
                        if !iodelay_enabled
                            && (conn.from_track == crate::state::IO_DELAY_ID
                                || conn.from_track.starts_with("iodelay:measurement:")
                                || conn.to_track == crate::state::IO_DELAY_ID
                                || conn.to_track.starts_with("iodelay:measurement:"))
                        {
                            continue;
                        }
                        restore_actions.push(Action::Connect {
                            from_track: conn.from_track,
                            from_port: conn.from_port,
                            to_track: conn.to_track,
                            to_port: conn.to_port,
                            kind: conn.kind,
                        });
                    }
                }
                Err(e) => {
                    warnings.push(format!("Failed to parse 'connections': {e}"));
                }
            }
        }
        if let Some(jack_routing) = loaded_jack_routing.as_ref() {
            let restore_jack = {
                let state = self.state.read().expect("state lock poisoned");
                Self::should_restore_jack_routing(&state.selected_backend)
            };
            if restore_jack {
                for connection in &jack_routing.connections {
                    restore_actions.push(Action::JackConnect {
                        source: connection.source.clone(),
                        destination: connection.destination.clone(),
                    });
                }
            }
        }
        {
            #[cfg(target_os = "macos")]
            let au_plugins = {
                let state = self.state.read().expect("state lock poisoned");
                state.au_plugins.clone()
            };
            let (vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (state.vst3_plugins.clone(), state.clap_plugins.clone())
            };
            let valid_track_names = session
                .get("tracks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|track| track.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect::<std::collections::BTreeSet<_>>();
            let graphs = crate::session_restore::plugin_support::merged_session_graphs(&session);
            if let Some(graphs) = graphs.as_object() {
                for (track_name, graph_v) in graphs {
                    if !valid_track_names.contains(track_name) {
                        tracing::warn!(
                            "Skipping plugin graph for unknown track '{}' (valid tracks: {:?})",
                            track_name,
                            valid_track_names
                        );
                        continue;
                    }
                    let has_plugin_payload =
                        crate::session_restore::plugin_support::graph_has_restore_payload(graph_v);
                    if !has_plugin_payload && !Self::graph_has_connectable_restore_payload(graph_v)
                    {
                        continue;
                    }
                    // Only a plugin payload replaces the track-level default
                    // passthrough; connectable-only graphs (folder inner
                    // connections, disabled defaults) replay on top of it.
                    if has_plugin_payload {
                        restore_actions.push(Action::TrackClearDefaultPassthrough {
                            track_name: track_name.clone(),
                        });
                    }
                    let Some(plugins_arr) = graph_v["plugins"].as_array() else {
                        continue;
                    };
                    let mut runtime_nodes = Vec::new();
                    let mut next_instance_id = 0usize;
                    for p in plugins_arr {
                        let Some(uri) = p["uri"].as_str() else {
                            continue;
                        };
                        match p.get("format").and_then(Value::as_str) {
                            Some("LV2") => {
                                #[cfg(unix)]
                                {
                                    let instance_id = next_instance_id;
                                    next_instance_id += 1;
                                    runtime_nodes.push(
                                        maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                            instance_id,
                                        ),
                                    );
                                    restore_actions.push(Action::TrackLoadLv2Plugin {
                                        track_name: track_name.clone(),
                                        plugin_uri: uri.to_string(),
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::lv2_state_from_json(&p["state"]) {
                                        restore_actions.push(Action::TrackSetLv2PluginState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    }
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
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                } else {
                                    warnings.push(format!(
                                        "VST3 plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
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
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::au_state_from_json(&p["state"]) {
                                        restore_actions.push(Action::TrackAuRestoreState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    }
                                } else {
                                    warnings.push(format!(
                                        "AU plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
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
                                let resolved = Self::resolve_clap_plugin_id(uri, &clap_plugins);
                                if let Some(plugin_id) = resolved {
                                    restore_actions.push(Action::TrackLoadClapPlugin {
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::clap_state_from_json_resolved(
                                        &p["state"],
                                        &session_root,
                                    ) {
                                        tracing::info!(%track_name, instance_id, state_len = state.bytes.len(), "load: restoring CLAP plugin state");
                                        restore_actions.push(Action::TrackClapRestoreState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    } else {
                                        tracing::info!(%track_name, instance_id, "load: no CLAP plugin state to restore");
                                    }
                                } else {
                                    warnings.push(format!(
                                        "CLAP plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }

                    if let Some(connections_arr) = graph_v["connections"].as_array() {
                        for c in connections_arr {
                            let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                                &c["from_node"],
                                &runtime_nodes,
                            ) else {
                                continue;
                            };
                            let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                                &c["to_node"],
                                &runtime_nodes,
                            ) else {
                                continue;
                            };
                            let Some(kind) = Self::kind_from_json(&c["kind"]) else {
                                continue;
                            };
                            let from_port = c["from_port"].as_u64().unwrap_or(0) as usize;
                            let to_port = c["to_port"].as_u64().unwrap_or(0) as usize;
                            match kind {
                                Kind::Audio => {
                                    restore_actions.push(Action::TrackConnectPluginAudio {
                                        track_name: track_name.clone(),
                                        from_node,
                                        from_port,
                                        to_node,
                                        to_port,
                                    })
                                }
                                Kind::MIDI => {
                                    restore_actions.push(Action::TrackConnectPluginMidi {
                                        track_name: track_name.clone(),
                                        from_node,
                                        from_port,
                                        to_node,
                                        to_port,
                                    })
                                }
                            }
                        }
                    }

                    if let Some(positions) = graph_v["plugin_positions"].as_object() {
                        let index_to_id: std::collections::HashMap<usize, usize> =
                            runtime_nodes
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, node)| match node {
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        id,
                                    )
                                    | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(target_os = "macos")]
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(unix)]
                                    maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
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
                                    .entry(track_name.clone())
                                    .or_default()
                                    .insert(instance_id, Point::new(x as f32, y as f32));
                            }
                        }
                    }

                    if let Some(connectable_arr) = graph_v["connectable_connections"].as_array() {
                        let index_to_id: std::collections::HashMap<usize, usize> =
                            runtime_nodes
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, node)| match node {
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        id,
                                    )
                                    | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(target_os = "macos")]
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(unix)]
                                    maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    _ => None,
                                })
                                .collect();
                        for conn in Self::connectable_connections_from_json(
                            &Value::Array(connectable_arr.clone()),
                            &index_to_id,
                        ) {
                            match conn.kind {
                                Kind::Audio => restore_actions.push(Action::TrackConnectAudio {
                                    track_name: track_name.clone(),
                                    from: conn.from,
                                    from_port: conn.from_port,
                                    to: conn.to,
                                    to_port: conn.to_port,
                                }),
                                Kind::MIDI => restore_actions.push(Action::TrackConnectMidi {
                                    track_name: track_name.clone(),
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
                        graph_v,
                        &mut restore_actions,
                    );
                }
            }
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.selected_slots.clear();
            state.selected_scene = None;
            state.slot_runtimes.clear();
            let track_names: Vec<String> = state.tracks.iter().map(|t| t.name.clone()).collect();
            for track_name in track_names {
                state.session.ensure_track_slots(&track_name);
            }
        }
        {
            let state = self.state.read().expect("state lock poisoned");
            for (track_name, slots) in &state.session.slots {
                for (scene_index, slot) in slots.iter().enumerate() {
                    if let Some(clip_ref) = slot.clip.as_ref() {
                        restore_actions.push(Action::TrackSetSessionSlot {
                            track_name: track_name.clone(),
                            scene_index,
                            clip_id: Some(clip_ref.clip_id.clone()),
                        });
                        restore_actions.push(Action::TrackSetSessionSlotGroove {
                            track_name: track_name.clone(),
                            scene_index,
                            groove: clip_ref.groove.clone(),
                        });
                    }
                    // Marks are synced for clipless slots as well: a stop or
                    // play mark without a clip still drives scene switches.
                    restore_actions.push(Action::TrackSetSessionSlotPlayEnabled {
                        track_name: track_name.clone(),
                        scene_index,
                        enabled: slot.play_stop_icon == Some(true),
                    });
                    restore_actions.push(Action::TrackSetSessionSlotStopEnabled {
                        track_name: track_name.clone(),
                        scene_index,
                        enabled: slot.play_stop_icon == Some(false),
                    });
                }
            }
        }
        if warnings.is_empty() {
            self.state.write().expect("state lock poisoned").message = "Session loaded".to_string();
        } else {
            let shown = warnings.len().min(8);
            let mut msg = format!("Session loaded with {} warning(s):", warnings.len());
            for warning in warnings.iter().take(shown) {
                msg.push_str("\n- ");
                msg.push_str(warning);
            }
            if warnings.len() > shown {
                msg.push_str(&format!("\n- ... and {} more", warnings.len() - shown));
            }
            self.state.write().expect("state lock poisoned").message = msg;
        }
        for track_name in frozen_tracks {
            restore_actions.push(Action::TrackSetFrozen {
                track_name,
                frozen: true,
            });
        }
        let engine_modulators: Vec<maolan_engine::modulator::Modulator> =
            self.modulators.iter().map(Into::into).collect();
        restore_actions.push(Action::SetModulators(engine_modulators));
        {
            let state = self.state.read().expect("state lock poisoned");
            restore_actions.push(Action::SetUnusedClips {
                audio: state
                    .unused_audio_clips
                    .iter()
                    .map(Self::audio_clip_to_data)
                    .collect(),
                midi: state
                    .unused_midi_clips
                    .iter()
                    .map(Self::midi_clip_to_data)
                    .collect(),
            });
        }
        restore_actions.push(Action::EndSessionRestore);
        tracing::info!(
            path = %path,
            elapsed_ms = load_start.elapsed().as_millis(),
            actions = restore_actions.len(),
            "session load prepared restore actions"
        );
        Ok(restore_actions)
    }

    pub(super) fn refresh_graphs_then_save_template(&mut self, path: String) -> Task<Message> {
        let track_names: Vec<String> = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        self.pending.pending_save_path = Some(path);
        self.pending.pending_save_tracks = track_names.iter().cloned().collect();
        self.pending.pending_save_clap_tracks = track_names.iter().cloned().collect();
        let clip_targets = self.clip_clap_snapshot_targets(&track_names);
        self.pending.pending_save_clap_clips = clip_targets.iter().cloned().collect();
        self.pending.pending_save_is_template = true;
        if self.pending.pending_save_tracks.is_empty() {
            let Some(path) = self.pending.pending_save_path.take() else {
                return Task::none();
            };
            if let Err(e) = self.save_template(path.clone()) {
                self.state.write().expect("state lock poisoned").message =
                    format!("Failed to save template: {}", e);
                return Task::none();
            }
            self.state.write().expect("state lock poisoned").message = "Template saved".to_string();
            return Task::none();
        }
        let tasks = track_names
            .into_iter()
            .flat_map(|track_name| {
                vec![
                    self.send(Action::TrackGetPluginGraph {
                        track_name: track_name.clone(),
                        include_state: true,
                    }),
                    self.send(Action::TrackSnapshotAllClapStates { track_name }),
                ]
            })
            .chain(
                clip_targets
                    .into_iter()
                    .map(|(track_name, clip_idx, instance_id)| {
                        self.send(Action::ClipClapSnapshotState {
                            track_name,
                            clip_idx,
                            instance_id,
                        })
                    }),
            )
            .collect::<Vec<_>>();
        Task::batch(tasks)
    }

    pub(super) fn refresh_graphs_then_save(&mut self, path: String) -> Task<Message> {
        let track_names: Vec<String> = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        self.pending.pending_save_path = Some(path);
        self.pending.pending_save_tracks = track_names.iter().cloned().collect();
        self.pending.pending_save_clap_tracks = track_names.iter().cloned().collect();
        let clip_targets = self.clip_clap_snapshot_targets(&track_names);
        for (_tn, _ci, _id) in &clip_targets {}
        self.pending.pending_save_clap_clips = clip_targets.iter().cloned().collect();
        self.pending.pending_save_is_template = false;
        if self.pending.pending_save_tracks.is_empty() {
            let Some(path) = self.pending.pending_save_path.take() else {
                return Task::none();
            };
            if let Err(e) = self.save(path.clone()) {
                self.session_ops.pending_exit_after_save = false;
                self.state.write().expect("state lock poisoned").message =
                    format!("Failed to save session: {}", e);
                return Task::none();
            }
            return self.send(Action::SetSessionPath(path));
        }
        tracing::info!(
            track_count = track_names.len(),
            clip_count = clip_targets.len(),
            "save: requesting CLAP state snapshots"
        );
        let tasks = track_names
            .into_iter()
            .flat_map(|track_name| {
                vec![
                    self.send(Action::TrackGetPluginGraph {
                        track_name: track_name.clone(),
                        include_state: true,
                    }),
                    self.send(Action::TrackSnapshotAllClapStates { track_name }),
                ]
            })
            .chain(
                clip_targets
                    .into_iter()
                    .map(|(track_name, clip_idx, instance_id)| {
                        self.send(Action::ClipClapSnapshotState {
                            track_name,
                            clip_idx,
                            instance_id,
                        })
                    }),
            )
            .collect::<Vec<_>>();
        Task::batch(tasks)
    }

    pub(super) fn apply_track_template(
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

        let track = {
            let state = self.state.read().expect("state lock poisoned");
            state.tracks.iter().find(|t| t.name == track_name).cloned()
        };
        let Some(track) = track else {
            return Task::done(Message::Response(Err(format!(
                "Track '{}' not found",
                track_name
            ))));
        };

        let audio = json.get("track").and_then(|t| t.get("audio"));
        let midi = json.get("track").and_then(|t| t.get("midi"));
        let t_audio_ins = audio
            .and_then(|a| a.get("ins"))
            .and_then(Value::as_u64)
            .unwrap_or(1) as usize;
        let t_audio_outs = audio
            .and_then(|a| a.get("outs"))
            .and_then(Value::as_u64)
            .unwrap_or(1) as usize;
        let t_midi_ins = midi
            .and_then(|m| m.get("ins"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;
        let t_midi_outs = midi
            .and_then(|m| m.get("outs"))
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize;

        if track.primary_audio_ins() != t_audio_ins
            || track.primary_audio_outs() != t_audio_outs
            || track.midi.ins != t_midi_ins
            || track.midi.outs != t_midi_outs
        {
            return Task::done(Message::Response(Err(format!(
                "Track '{}' input/output counts do not match template",
                track_name
            ))));
        }

        let clear = self.send(Action::TrackClearPlugins {
            track_name: track_name.clone(),
        });
        let load = self.load_track_template(track_name, template_name);
        clear.chain(load)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        sync::{Arc, LazyLock, Mutex},
        time::{SystemTime, UNIX_EPOCH},
    };

    static ENV_GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    fn peak_test_root(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("maolan_{label}_{unique}"))
    }

    fn app_with_peak_clip(session_root: &Path, peaks: crate::state::ClipPeaks) -> Maolan {
        fs::create_dir_all(session_root.join("audio")).expect("create audio directory");
        Maolan::write_wav_f32(
            &session_root.join("audio/clip.wav"),
            &[0.1; 2048],
            1,
            48_000,
        )
        .expect("write test WAV");

        let app = Maolan::default();
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio/clip.wav".to_string(),
            length: 2048,
            source_length_samples: 2048,
            peaks,
            ..Default::default()
        });
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(track);
        app
    }

    fn save_peak_test_session(app: &Maolan, session_root: &Path) {
        app.save(session_root.to_string_lossy().to_string())
            .expect("save peak test session");
    }

    #[test]
    fn export_render_mode_to_json_mixdown() {
        let result = Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::Mixdown);
        assert_eq!(result, json!("mixdown"));
    }

    #[test]
    fn export_render_mode_to_json_stems_post_fader() {
        let result =
            Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::StemsPostFader);
        assert_eq!(result, json!("stems_post_fader"));
    }

    #[test]
    fn export_render_mode_to_json_stems_pre_fader() {
        let result =
            Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::StemsPreFader);
        assert_eq!(result, json!("stems_pre_fader"));
    }

    #[test]
    fn export_render_mode_from_json_mixdown() {
        let result = Maolan::export_render_mode_from_json(Some(&json!("mixdown")));
        assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
    }

    #[test]
    fn export_render_mode_from_json_stems_post_fader() {
        let result = Maolan::export_render_mode_from_json(Some(&json!("stems_post_fader")));
        assert!(matches!(
            result,
            crate::message::ExportRenderMode::StemsPostFader
        ));
    }

    #[test]
    fn export_render_mode_from_json_stems_pre_fader() {
        let result = Maolan::export_render_mode_from_json(Some(&json!("stems_pre_fader")));
        assert!(matches!(
            result,
            crate::message::ExportRenderMode::StemsPreFader
        ));
    }

    #[test]
    fn export_render_mode_from_json_defaults_to_mixdown() {
        let result = Maolan::export_render_mode_from_json(Some(&json!("unknown")));
        assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
        let result = Maolan::export_render_mode_from_json(None);
        assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
    }

    #[test]
    fn export_bit_depth_to_json_int16() {
        let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int16);
        assert_eq!(result, json!("int16"));
    }

    #[test]
    fn export_bit_depth_to_json_int24() {
        let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int24);
        assert_eq!(result, json!("int24"));
    }

    #[test]
    fn export_bit_depth_to_json_int32() {
        let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int32);
        assert_eq!(result, json!("int32"));
    }

    #[test]
    fn export_bit_depth_to_json_float32() {
        let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Float32);
        assert_eq!(result, json!("float32"));
    }

    #[test]
    fn export_bit_depth_from_json_int16() {
        let result = Maolan::export_bit_depth_from_json(Some(&json!("int16")));
        assert!(matches!(result, crate::message::ExportBitDepth::Int16));
    }

    #[test]
    fn export_bit_depth_from_json_int32() {
        let result = Maolan::export_bit_depth_from_json(Some(&json!("int32")));
        assert!(matches!(result, crate::message::ExportBitDepth::Int32));
    }

    #[test]
    fn export_bit_depth_from_json_float32() {
        let result = Maolan::export_bit_depth_from_json(Some(&json!("float32")));
        assert!(matches!(result, crate::message::ExportBitDepth::Float32));
    }

    #[test]
    fn export_bit_depth_from_json_defaults_to_int24() {
        let result = Maolan::export_bit_depth_from_json(Some(&json!("unknown")));
        assert!(matches!(result, crate::message::ExportBitDepth::Int24));
        let result = Maolan::export_bit_depth_from_json(None);
        assert!(matches!(result, crate::message::ExportBitDepth::Int24));
    }

    #[test]
    fn export_dither_to_json_none() {
        let result = Maolan::export_dither_to_json(crate::message::ExportDither::None);
        assert_eq!(result, json!("none"));
    }

    #[test]
    fn export_dither_to_json_rectangular() {
        let result = Maolan::export_dither_to_json(crate::message::ExportDither::Rectangular);
        assert_eq!(result, json!("rectangular"));
    }

    #[test]
    fn export_dither_to_json_triangular() {
        let result = Maolan::export_dither_to_json(crate::message::ExportDither::Triangular);
        assert_eq!(result, json!("triangular"));
    }

    #[test]
    fn export_dither_from_json_parses_variants() {
        let result = Maolan::export_dither_from_json(Some(&json!("none")));
        assert!(matches!(result, crate::message::ExportDither::None));
        let result = Maolan::export_dither_from_json(Some(&json!("rectangular")));
        assert!(matches!(result, crate::message::ExportDither::Rectangular));
        let result = Maolan::export_dither_from_json(Some(&json!("triangular")));
        assert!(matches!(result, crate::message::ExportDither::Triangular));
    }

    #[test]
    fn export_dither_from_json_defaults_to_triangular() {
        let result = Maolan::export_dither_from_json(Some(&json!("unknown")));
        assert!(matches!(result, crate::message::ExportDither::Triangular));
        let result = Maolan::export_dither_from_json(None);
        assert!(matches!(result, crate::message::ExportDither::Triangular));
    }

    #[test]
    fn musical_key_from_json_parses_key() {
        let result = Maolan::musical_key_from_json(Some(&json!("A minor")));
        assert_eq!(
            result,
            crate::state::MusicalKey {
                root: crate::state::NoteName::A,
                mode: crate::state::KeyMode::Minor
            }
        );
    }

    #[test]
    fn musical_key_from_json_defaults_to_c_major() {
        assert_eq!(
            Maolan::musical_key_from_json(None),
            crate::state::MusicalKey::default()
        );
        assert_eq!(
            Maolan::musical_key_from_json(Some(&json!("not a key"))),
            crate::state::MusicalKey::default()
        );
        assert_eq!(
            Maolan::musical_key_from_json(Some(&json!(42))),
            crate::state::MusicalKey::default()
        );
    }

    #[test]
    fn export_normalize_mode_to_json_peak() {
        let result =
            Maolan::export_normalize_mode_to_json(crate::message::ExportNormalizeMode::Peak);
        assert_eq!(result, json!("peak"));
    }

    #[test]
    fn export_normalize_mode_to_json_loudness() {
        let result =
            Maolan::export_normalize_mode_to_json(crate::message::ExportNormalizeMode::Loudness);
        assert_eq!(result, json!("loudness"));
    }

    #[test]
    fn export_normalize_mode_from_json_peak() {
        let result = Maolan::export_normalize_mode_from_json(Some(&json!("peak")));
        assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
    }

    #[test]
    fn export_normalize_mode_from_json_loudness() {
        let result = Maolan::export_normalize_mode_from_json(Some(&json!("loudness")));
        assert!(matches!(
            result,
            crate::message::ExportNormalizeMode::Loudness
        ));
    }

    #[test]
    fn export_normalize_mode_from_json_defaults_to_peak() {
        let result = Maolan::export_normalize_mode_from_json(Some(&json!("unknown")));
        assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
        let result = Maolan::export_normalize_mode_from_json(None);
        assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
    }

    #[test]
    fn kind_to_json_audio() {
        assert_eq!(Maolan::kind_to_json(Kind::Audio), json!("audio"));
    }

    #[test]
    fn kind_to_json_midi() {
        assert_eq!(Maolan::kind_to_json(Kind::MIDI), json!("midi"));
    }

    #[test]
    fn kind_from_json_audio() {
        let result = Maolan::kind_from_json(&json!("audio"));
        assert_eq!(result, Some(Kind::Audio));
    }

    #[test]
    fn kind_from_json_midi() {
        let result = Maolan::kind_from_json(&json!("midi"));
        assert_eq!(result, Some(Kind::MIDI));
    }

    #[test]
    fn kind_from_json_unknown() {
        let result = Maolan::kind_from_json(&json!("unknown"));
        assert_eq!(result, None);
    }

    #[test]
    fn save_track_as_template_writes_plugin_graph() {
        let _guard = ENV_GUARD.lock().expect("lock env guard");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_home = std::env::temp_dir().join(format!("maolan_track_template_save_{unique}"));
        let template_dir = temp_home.join(".config/maolan/daw/track_templates/Drums");

        let old_home = std::env::var("HOME").ok();
        unsafe {
            std::env::set_var("HOME", &temp_home);
        }

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tracks.push(crate::state::Track::new(
                "Drums".to_string(),
                0.0,
                2,
                2,
                0,
                0,
            ));
            let plugin = maolan_engine::message::PluginGraphPlugin {
                node: maolan_engine::message::PluginGraphNode::ClapPluginInstance(0),
                instance_id: 0,
                format: "CLAP".to_string(),
                uri: "/fake/DrumMachine.clap".to_string(),
                plugin_id: "com.example.drummachine".to_string(),
                name: "Fake Drum Machine".to_string(),
                main_audio_inputs: 2,
                main_audio_outputs: 2,
                audio_inputs: 2,
                audio_outputs: 2,
                midi_inputs: 0,
                midi_outputs: 0,
                state: None,
                bypassed: false,
            };
            state.plugin_graphs_by_track.insert(
                "Drums".to_string(),
                (
                    vec![plugin],
                    vec![maolan_engine::message::PluginGraphConnection {
                        from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                        from_port: 0,
                        to_node: maolan_engine::message::PluginGraphNode::ClapPluginInstance(0),
                        to_port: 0,
                        kind: Kind::Audio,
                    }],
                ),
            );
        }

        let _ = app.save_track_as_template("Drums", template_dir.to_string_lossy().to_string());

        if let Some(home) = old_home {
            unsafe {
                std::env::set_var("HOME", home);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }

        let track_json_path = template_dir.join("track.json");
        assert!(track_json_path.exists(), "track template file should exist");
        let metadata = track_json_path.metadata().expect("file metadata");
        assert!(
            metadata.len() > 0,
            "track template file should not be empty"
        );
        let saved: serde_json::Value =
            serde_json::from_reader(File::open(&track_json_path).expect("open track template"))
                .expect("parse track template");

        let plugins = saved["graph"]["plugins"].as_array().expect("plugins array");
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0]["format"], "CLAP");
        // CLAP plugins should be saved by their plugin ID, not the full file path.
        assert_eq!(plugins[0]["uri"], "com.example.drummachine");

        let connections = saved["graph"]["connections"]
            .as_array()
            .expect("connections array");
        assert_eq!(connections.len(), 1);

        let _ = fs::remove_dir_all(&temp_home);
    }

    #[test]
    fn build_track_template_actions_replaces_default_bypass_with_saved_connections() {
        let app = Maolan::default();
        let json = json!({
            "track": {"name": "Drums", "audio": {"ins": 2, "outs": 2}, "midi": {"ins": 0, "outs": 0}},
            "graph": {
                "plugins": [
                    {"format": "VST3", "uri": "/fake/plugin.vst3", "state": null}
                ],
                "connections": [
                    {"from_node": {"type": "track_input"}, "from_port": 0, "to_node": {"type": "vst3_plugin", "plugin_index": 0}, "to_port": 0, "kind": "audio"}
                ]
            }
        });

        let actions = app.build_track_template_actions("MyDrums", &json);

        assert!(actions.iter().any(|a| matches!(
            a,
            Action::TrackLoadVst3Plugin {
                track_name,
                plugin_id,
                instance_id: Some(0),
                ..
            } if track_name == "MyDrums" && plugin_id == "/fake/plugin.vst3"
        )));

        assert!(matches!(
            actions.first(),
            Some(Action::TrackClearDefaultPassthrough { track_name }) if track_name == "MyDrums"
        ));
        assert!(actions.iter().any(|a| matches!(
            a,
            Action::TrackConnectPluginAudio {
                track_name,
                from_node,
                to_node,
                ..
            } if track_name == "MyDrums"
                && matches!(from_node, maolan_engine::message::PluginGraphNode::TrackInput)
                && matches!(to_node, maolan_engine::message::PluginGraphNode::Vst3PluginInstance(0))
        )));
    }

    #[test]
    fn track_template_empty_routing_clears_default_passthrough() {
        let app = Maolan::default();
        let json = json!({
            "graph": {"plugins": [], "connections": [], "connectable_connections": []}
        });
        let actions = app.build_track_template_actions("Disconnected", &json);
        assert_eq!(actions.len(), 1);
        assert!(matches!(
            &actions[0],
            Action::TrackClearDefaultPassthrough { track_name } if track_name == "Disconnected"
        ));
    }

    #[test]
    fn build_track_template_actions_resolves_clap_plugin_id() {
        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state
                .clap_plugins
                .push(maolan_engine::clap::ClapPluginInfo {
                    id: "com.example.drummachine".to_string(),
                    path: "/usr/lib/clap/DrumMachine.clap::com.example.drummachine".to_string(),
                    name: "Drum Machine".to_string(),
                    capabilities: None,
                });
        }
        let json = json!({
            "track": {"name": "Drums", "audio": {"ins": 2, "outs": 2}, "midi": {"ins": 0, "outs": 0}},
            "graph": {
                "plugins": [
                    {"format": "CLAP", "uri": "com.example.drummachine", "state": null}
                ],
                "connections": []
            }
        });

        let actions = app.build_track_template_actions("MyDrums", &json);

        assert!(actions.iter().any(|a| matches!(
            a,
            Action::TrackLoadClapPlugin {
                track_name,
                plugin_id,
                instance_id: Some(0),
                ..
            } if track_name == "MyDrums" && plugin_id == "com.example.drummachine"
        )));
    }

    #[test]
    fn disabled_default_connections_json_detects_missing_child_outputs() {
        let mut folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 2, 2, 2);
        folder.is_folder = true;
        let mut child = crate::state::Track::new("Child".to_string(), 0.0, 2, 2, 2, 2);
        child.parent_track = Some("Folder".to_string());
        let tracks = vec![folder.clone(), child];
        let actual = vec![
            ConnectableConnection {
                from: ConnectableRef::ChildTrack("Child".to_string()),
                from_port: 0,
                to: ConnectableRef::TrackOutput,
                to_port: 0,
                kind: Kind::Audio,
            },
            ConnectableConnection {
                from: ConnectableRef::ChildTrack("Child".to_string()),
                from_port: 0,
                to: ConnectableRef::TrackOutput,
                to_port: 2,
                kind: Kind::MIDI,
            },
        ];

        let disabled = Maolan::disabled_default_connections_json(&folder, &tracks, &actual);

        assert_eq!(disabled.len(), 2);
        assert!(disabled.iter().any(|d| {
            d["child"] == "Child"
                && d["from_port"] == 1
                && d["to_port"] == 1
                && d["kind"] == "audio"
        }));
        assert!(disabled.iter().any(|d| {
            d["child"] == "Child" && d["from_port"] == 1 && d["to_port"] == 3 && d["kind"] == "midi"
        }));
    }

    #[test]
    fn apply_disabled_default_connections_generates_disconnect_actions() {
        let graph = json!({
            "disabled_default_connections": [
                {"child": "Child", "from_port": 0, "to_port": 0, "kind": "audio"},
                {"child": "Child", "from_port": 1, "to_port": 3, "kind": "midi"}
            ]
        });
        let mut actions = Vec::new();
        Maolan::apply_disabled_default_connections("Folder", &graph, &mut actions);

        assert_eq!(actions.len(), 2);
        assert!(matches!(
            actions[0],
            Action::TrackDisconnectAudio {
                ref track_name,
                ref from,
                from_port,
                ref to,
                to_port,
            } if track_name == "Folder"
                && from == &ConnectableRef::ChildTrack("Child".to_string())
                && from_port == 0
                && to == &ConnectableRef::TrackOutput
                && to_port == 0
        ));
        assert!(matches!(
            actions[1],
            Action::TrackDisconnectMidi {
                ref track_name,
                ref from,
                from_port,
                ref to,
                to_port,
            } if track_name == "Folder"
                && from == &ConnectableRef::ChildTrack("Child".to_string())
                && from_port == 1
                && to == &ConnectableRef::TrackOutput
                && to_port == 3
        ));
    }

    #[test]
    fn connectable_only_graph_has_restore_payload() {
        // A folder whose only saved routing is inner connections (and
        // disabled defaults) must still be restored; graphs like this were
        // previously skipped because they have no plugin payload.
        let folder_graph = json!({
            "plugins": [],
            "connections": [],
            "connectable_connections": [
                {
                    "from": {"type": "child_track", "name": "left 1"},
                    "from_port": 0,
                    "to": {"type": "track_output"},
                    "to_port": 0,
                    "kind": "audio"
                }
            ],
            "disabled_default_connections": [
                {"child": "right 1", "from_port": 0, "to_port": 0, "kind": "audio"}
            ]
        });
        assert!(Maolan::graph_has_connectable_restore_payload(&folder_graph));

        let empty_folder_graph = json!({
            "plugins": [],
            "connections": [],
            "connectable_connections": [],
            "disabled_default_connections": []
        });
        assert!(!Maolan::graph_has_connectable_restore_payload(
            &empty_folder_graph
        ));
    }

    #[test]
    fn save_reuses_peak_file_after_legacy_adoption_and_clip_move() {
        let session_root = peak_test_root("peak_reuse");
        let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
        save_peak_test_session(&app, &session_root);

        let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
        let peaks_path = session_root.join(&rel);
        let sentinel = b"existing peak bytes must remain untouched";
        fs::write(&peaks_path, sentinel).expect("replace peaks with sentinel");
        fs::remove_file(Maolan::peak_cache_metadata_path(&peaks_path))
            .expect("remove metadata to simulate a legacy cache");

        save_peak_test_session(&app, &session_root);
        assert_eq!(fs::read(&peaks_path).expect("read legacy peaks"), sentinel);
        assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

        {
            let mut state = app.state.write().expect("state lock poisoned");
            let track = &mut state.tracks[0];
            track.name = "Renamed".to_string();
            track.audio.clips[0].start = 48_000;
        }
        save_peak_test_session(&app, &session_root);

        assert_eq!(fs::read(&peaks_path).expect("read moved peaks"), sentinel);
        let session: Value = serde_json::from_reader(
            File::open(session_root.join("main.json")).expect("open saved session"),
        )
        .expect("parse saved session");
        assert_eq!(session["tracks"][0]["audio"]["clips"][0]["peaks_file"], rel);

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn save_rewrites_peaks_when_source_changes() {
        let session_root = peak_test_root("peak_source_change");
        let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
        save_peak_test_session(&app, &session_root);

        let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
        let peaks_path = session_root.join(&rel);
        fs::write(session_root.join("audio/clip.wav"), b"replacement source")
            .expect("replace source");
        app.state.write().expect("state lock poisoned").tracks[0]
            .audio
            .clips[0]
            .peaks = Arc::new(vec![vec![[-0.8, 0.8]; 1024]]);

        save_peak_test_session(&app, &session_root);

        let saved: Value =
            serde_json::from_reader(File::open(&peaks_path).expect("open rewritten peaks"))
                .expect("parse rewritten peaks");
        assert_eq!(saved["peaks"][0][0], json!([-0.8_f32, 0.8_f32]));
        let metadata = Maolan::read_peak_cache_metadata(&peaks_path).expect("read peak metadata");
        assert_eq!(
            metadata.source_size,
            fs::metadata(session_root.join("audio/clip.wav"))
                .expect("source metadata")
                .len()
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn save_rewrites_peaks_when_algorithm_version_changes() {
        let session_root = peak_test_root("peak_algorithm_change");
        let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
        save_peak_test_session(&app, &session_root);

        let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
        let peaks_path = session_root.join(&rel);
        let mut metadata = Maolan::read_peak_cache_metadata(&peaks_path).expect("read metadata");
        metadata.algorithm_version += 1;
        Maolan::write_peak_cache_metadata(&peaks_path, &metadata).expect("write old metadata");
        app.state.write().expect("state lock poisoned").tracks[0]
            .audio
            .clips[0]
            .peaks = Arc::new(vec![vec![[-0.6, 0.6]; 1024]]);

        save_peak_test_session(&app, &session_root);

        let saved: Value =
            serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
                .expect("parse regenerated peaks");
        assert_eq!(saved["peaks"][0][0], json!([-0.6_f32, 0.6_f32]));
        assert_eq!(
            Maolan::read_peak_cache_metadata(&peaks_path)
                .expect("read regenerated metadata")
                .algorithm_version,
            1
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn save_regenerates_missing_peak_file() {
        let session_root = peak_test_root("peak_missing");
        let app = app_with_peak_clip(&session_root, Arc::new(Vec::new()));
        let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
        app.state.write().expect("state lock poisoned").tracks[0]
            .audio
            .clips[0]
            .peaks_file = Some(rel.clone());

        save_peak_test_session(&app, &session_root);

        let peaks_path = session_root.join(&rel);
        let saved: Value =
            serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
                .expect("parse regenerated peaks");
        assert_eq!(saved["peaks"][0].as_array().map(Vec::len), Some(2048));
        assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn save_regenerates_missing_peak_file_for_compressed_clip() {
        let session_root = peak_test_root("peak_missing_mp3");
        let app = app_with_peak_clip(&session_root, Arc::new(Vec::new()));
        let source_path = session_root.join("audio/clip.mp3");
        maolan_engine::audio_codec::encode_audio_to_file(
            &source_path,
            &[0.1; 2048],
            1,
            48_000,
            maolan_engine::audio_codec::AudioEncodeFormat::Mp3,
            maolan_engine::audio_codec::AudioDither::None,
        )
        .expect("write test MP3");
        app.state.write().expect("state lock poisoned").tracks[0]
            .audio
            .clips[0]
            .name = "audio/clip.mp3".to_string();

        save_peak_test_session(&app, &session_root);

        let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.mp3");
        let peaks_path = session_root.join(&rel);
        let saved: Value =
            serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
                .expect("parse regenerated peaks");
        assert!(!saved["peaks"][0].as_array().expect("peak bins").is_empty());
        assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn load_defers_track_set_parent_until_all_tracks_are_added() {
        // Session files list tracks in display order, which can place folder
        // children before their parent folder. The engine rejects TrackSetParent
        // when the parent does not exist yet, so every AddTrack must be queued
        // before any TrackSetParent, regardless of the saved track order.
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_parent_order_{unique}"));

        let app = Maolan::default();
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let mut session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        session["tracks"] = json!([
            {
                "name": "Child",
                "armed": false,
                "muted": false,
                "soloed": false,
                "audio": {"ins": 1, "outs": 1, "clips": []},
                "midi": {"ins": 0, "outs": 0, "clips": []},
                "primary_audio_ins": 1,
                "primary_audio_outs": 1,
                "is_folder": false,
                "parent_track": "Folder",
                "input_monitor": [],
                "disk_monitor": [],
                "midi_input_monitor": [],
                "midi_disk_monitor": [],
                "midi_lane_channels": [],
                "automation_lanes": []
            },
            {
                "name": "Folder",
                "armed": false,
                "muted": false,
                "soloed": false,
                "audio": {"ins": 0, "outs": 2, "clips": []},
                "midi": {"ins": 0, "outs": 0, "clips": []},
                "primary_audio_ins": 0,
                "primary_audio_outs": 2,
                "is_folder": true,
                "parent_track": null,
                "input_monitor": [],
                "disk_monitor": [],
                "midi_input_monitor": [],
                "midi_disk_monitor": [],
                "midi_lane_channels": [],
                "automation_lanes": []
            }
        ]);
        serde_json::to_writer(
            File::create(&session_path).expect("create session file"),
            &session,
        )
        .expect("write session file");

        let mut restored = Maolan::default();
        let actions = restored
            .load_restore_actions(session_root.to_string_lossy().to_string())
            .expect("load session");

        let add_child = actions
            .iter()
            .position(|a| matches!(a, Action::AddTrack { name, .. } if name == "Child"));
        let add_folder = actions
            .iter()
            .position(|a| matches!(a, Action::AddTrack { name, .. } if name == "Folder"));
        let set_parent = actions.iter().position(|a| {
            matches!(
                a,
                Action::TrackSetParent {
                    track_name,
                    parent_name: Some(parent),
                } if track_name == "Child" && parent == "Folder"
            )
        });
        let (Some(add_child), Some(add_folder), Some(set_parent)) =
            (add_child, add_folder, set_parent)
        else {
            panic!("expected AddTrack and TrackSetParent restore actions");
        };
        assert!(
            add_folder < set_parent,
            "parent folder must be added before the child is parented"
        );
        assert!(
            add_child < set_parent,
            "child track must be added before it is parented"
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }
}

#[test]
fn midi_editor_view_mode_roundtrips() {
    let mode = crate::message::MidiEditorViewMode::DrumGrid;
    let json = serde_json::to_value(mode).unwrap();
    assert_eq!(json, serde_json::json!("drumgrid"));
    let back: crate::message::MidiEditorViewMode = serde_json::from_value(json).unwrap();
    assert!(matches!(back, crate::message::MidiEditorViewMode::DrumGrid));
}
