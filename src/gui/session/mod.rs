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

mod branch_template;
mod load;
mod load_connections;
mod load_graphs;
mod load_settings;
mod load_tracks;
mod save;
mod template;
#[cfg(test)]
mod tests;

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
