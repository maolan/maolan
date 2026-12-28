use super::*;

impl Maolan {
    pub(in crate::gui) fn quantize_meter_db(level_db: f32) -> f32 {
        let step = METER_QUANTIZE_STEP_DB;
        ((level_db / step).round() * step).clamp(-90.0, 20.0)
    }

    pub(in crate::gui) fn reset_track_plugin_view_state(state: &mut crate::state::StateData) {
        state.plugin_graph_connecting = None;
        state.plugin_graph_moving_plugin = None;
        state.plugin_graph_last_plugin_click = None;
        state.plugin_graph_selected_plugins.clear();
        state.plugin_graph_selected_connections.clear();
        state.plugin_graph_selected_connectable_connections.clear();
    }

    pub(in crate::gui) fn load_track_connection_view(
        &self,
        state: &mut crate::state::StateData,
        track_name: &str,
    ) -> Task<Message> {
        state.plugin_graph_track = Some(track_name.to_string());
        state.plugin_graph_clip = None;
        Self::reset_track_plugin_view_state(state);
        if let Some((plugins, connections)) = state.plugin_graphs_by_track.get(track_name).cloned()
        {
            state.plugin_graph_plugins = plugins.clone();
            state.plugin_graph_connections = connections;
            let track_positions = state
                .plugin_graph_plugin_positions
                .entry(track_name.to_string())
                .or_default();
            for (idx, plugin) in plugins.iter().enumerate() {
                let fallback = Point::new(200.0 + idx as f32 * 180.0, 220.0);
                track_positions
                    .entry(plugin.instance_id)
                    .or_insert(fallback);
            }
        }

        let node_size = 140.0_f32;
        let spacing = 40.0_f32;
        let start_x = 80.0_f32;
        let folder_y = 80.0_f32;
        let children_y = folder_y + node_size + spacing;
        let canvas_w = self.size.width.max(600.0);
        let default_position = Point::new(100.0, 100.0);

        if let Some(track_idx) = state.tracks.iter().position(|t| t.name == track_name)
            && state.tracks[track_idx].position == default_position
        {
            state.tracks[track_idx].position = Point::new(start_x, folder_y);

            let child_names: Vec<String> = state
                .tracks
                .iter()
                .filter(|t| t.parent_track.as_deref() == Some(track_name))
                .map(|t| t.name.clone())
                .collect();

            if !child_names.is_empty() {
                let cols = ((canvas_w - start_x * 2.0) / (node_size + spacing))
                    .floor()
                    .max(1.0) as usize;
                let cols = cols.min(child_names.len());
                for (i, name) in child_names.iter().enumerate() {
                    let col = i % cols;
                    let row = i / cols;
                    let x = start_x + col as f32 * (node_size + spacing);
                    let y = children_y + row as f32 * (node_size + spacing);
                    if let Some(child) = state.tracks.iter_mut().find(|t| t.name == *name)
                        && child.position == default_position
                    {
                        child.position = Point::new(x, y);
                    }
                }
            }
        }

        self.send(Action::TrackGetPluginGraph {
            track_name: track_name.to_string(),
            include_state: false,
        })
    }

    pub(in crate::gui) fn open_track_plugins_followup(&self, _track_name: String) -> Task<Message> {
        self.send(Action::TrackGetPluginGraph {
            track_name: _track_name,
            include_state: false,
        })
    }

    pub(in crate::gui) fn maybe_refresh_plugin_graph_for_track(
        &self,
        track_name: &str,
    ) -> Option<Task<Message>> {
        if self.track_has_open_plugin_graph(track_name) {
            Some(self.send(Action::TrackGetPluginGraph {
                track_name: track_name.to_string(),
                include_state: false,
            }))
        } else {
            None
        }
    }

    pub(in crate::gui) fn track_has_open_plugin_graph(&self, track_name: &str) -> bool {
        platform_caps::SUPPORTS_PLUGIN_GRAPH && {
            let state = self.state.read().expect("state lock poisoned");
            state.plugin_graph_clip.is_none()
                && state.plugin_graph_track.as_deref() == Some(track_name)
        }
    }

    pub(in crate::gui) fn save_open_clip_plugin_graph(
        state: &mut crate::state::StateData,
    ) -> Option<maolan_engine::message::Action> {
        let target = state.plugin_graph_clip.clone()?;
        if let Some(track) = state
            .tracks
            .iter_mut()
            .find(|track| track.name == target.track_name)
            && let Some(clip) = track.audio.clips.get_mut(target.clip_idx)
        {
            let graph_json = Self::plugin_graph_snapshot_to_json(
                clip.plugin_graph_json.as_ref(),
                &state.plugin_graph_plugins,
                &state.plugin_graph_connections,
            );
            clip.plugin_graph_json = Some(graph_json);
            return Some(Action::SetClipPluginGraphJson {
                track_name: target.track_name,
                clip_index: target.clip_idx,
                plugin_graph_json: clip.plugin_graph_json.clone(),
            });
        }
        None
    }

    pub(in crate::gui) fn default_clip_plugin_graph_json(
        audio_ins: usize,
        audio_outs: usize,
    ) -> serde_json::Value {
        let connections = (0..audio_ins.min(audio_outs))
            .map(|port| {
                serde_json::json!({
                    "from_node": "TrackInput",
                    "from_port": port,
                    "to_node": "TrackOutput",
                    "to_port": port,
                    "kind": "Audio",
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "plugins": [],
            "connections": connections,
        })
    }

    #[allow(dead_code)]
    pub(in crate::gui) fn clip_plugin_graph_json_or_default(
        graph_json: Option<serde_json::Value>,
        audio_ins: usize,
        audio_outs: usize,
    ) -> serde_json::Value {
        graph_json.unwrap_or_else(|| Self::default_clip_plugin_graph_json(audio_ins, audio_outs))
    }

    pub(crate) fn audio_clip_to_data(
        clip: &crate::state::AudioClip,
    ) -> maolan_engine::message::AudioClipData {
        let mut data = maolan_engine::message::AudioClipData {
            id: clip.id.clone(),
            name: clip.name.clone(),
            start: clip.start,
            length: clip.length,
            offset: clip.offset,
            input_channel: clip.input_channel,
            muted: clip.muted,
            reversed: clip.reversed,
            groove: clip.groove.clone(),
            gain_db: clip.gain_db,
            peaks_file: clip.peaks_file.clone(),
            fade_enabled: clip.fade_enabled,
            fade_in_samples: clip.fade_in_samples,
            fade_out_samples: clip.fade_out_samples,
            preview_name: clip.pitch_correction_preview_name.clone(),
            source_name: clip.pitch_correction_source_name.clone(),
            source_offset: clip.pitch_correction_source_offset,
            source_length: clip.pitch_correction_source_length,
            pitch_correction_points: clip
                .pitch_correction_points
                .iter()
                .map(|point| maolan_engine::message::PitchCorrectionPointData {
                    note_id: point.note_id,
                    start_sample: point.start_sample,
                    length_samples: point.length_samples,
                    detected_midi_pitch: point.detected_midi_pitch,
                    target_midi_pitch: point.target_midi_pitch,
                    clarity: point.clarity,
                })
                .collect(),
            pitch_correction_frame_likeness: clip.pitch_correction_frame_likeness,
            pitch_correction_inertia_ms: clip.pitch_correction_inertia_ms,
            pitch_correction_formant_compensation: clip.pitch_correction_formant_compensation,
            pitch_correction_detector: clip.pitch_correction_detector,
            pitch_correction_mode: clip.pitch_correction_mode,
            plugin_graph_json: clip.plugin_graph_json.clone(),
            grouped_clips: clip
                .grouped_clips
                .iter()
                .map(Self::audio_clip_to_data)
                .collect(),
            layers: clip
                .layers
                .iter()
                .map(|layer| Self::audio_layer_to_data(clip, layer))
                .collect(),
            content_kind: clip.content_kind,
            layer_manifest: clip.layer_manifest.clone(),
        };
        for child in &mut data.grouped_clips {
            child.fade_enabled = false;
            child.fade_in_samples = 0;
            child.fade_out_samples = 0;
        }
        data
    }

    fn audio_layer_to_data(
        parent: &crate::state::AudioClip,
        layer: &crate::state::AudioClipLayer,
    ) -> maolan_engine::message::AudioClipLayerData {
        let start_delta = parent.start as i128 - layer.clip.start as i128;
        let offset = if start_delta >= 0 {
            layer.clip.offset.saturating_add(start_delta as usize)
        } else {
            layer
                .clip
                .offset
                .saturating_sub(start_delta.unsigned_abs() as usize)
        };
        let mut clip = Self::audio_clip_to_data(&layer.clip);
        clip.start = parent.start;
        clip.length = parent.length;
        clip.offset = offset;
        maolan_engine::message::AudioClipLayerData {
            id: layer.id.clone(),
            name: layer.name.clone(),
            role: layer.role.clone(),
            color: layer.color,
            kind: layer.kind.clone(),
            muted: layer.muted,
            solo: layer.solo,
            donor_point_indices: layer.donor_point_indices.clone(),
            clip,
        }
    }

    pub(crate) fn audio_clip_from_data(
        data: &maolan_engine::message::AudioClipData,
        max_length_samples: usize,
        source_length_samples: usize,
    ) -> crate::state::AudioClip {
        let mut clip = crate::state::AudioClip {
            id: data.id.clone(),
            name: data.name.clone(),
            start: data.start,
            length: data.length,
            offset: data.offset,
            input_channel: data.input_channel,
            muted: data.muted,
            reversed: data.reversed,
            groove: data.groove.clone(),
            gain_db: data.gain_db,
            edit_actions: Vec::new(),
            max_length_samples,
            source_length_samples,
            peaks_file: data.peaks_file.clone(),
            peaks: Default::default(),
            fade_enabled: data.fade_enabled,
            fade_in_samples: data.fade_in_samples,
            fade_out_samples: data.fade_out_samples,
            pitch_correction_preview_name: data.preview_name.clone(),
            pitch_correction_source_name: data.source_name.clone(),
            pitch_correction_source_offset: data.source_offset,
            pitch_correction_source_length: data.source_length,
            pitch_correction_points: data
                .pitch_correction_points
                .iter()
                .map(|point| crate::state::PitchCorrectionPoint {
                    layer_id: None,
                    note_id: point.note_id,
                    start_sample: point.start_sample,
                    length_samples: point.length_samples,
                    detected_midi_pitch: point.detected_midi_pitch,
                    target_midi_pitch: point.target_midi_pitch,
                    clarity: point.clarity,
                })
                .collect(),
            pitch_correction_frame_likeness: data.pitch_correction_frame_likeness,
            pitch_correction_inertia_ms: data.pitch_correction_inertia_ms,
            pitch_correction_formant_compensation: data.pitch_correction_formant_compensation,
            pitch_correction_detector: data.pitch_correction_detector,
            pitch_correction_mode: data.pitch_correction_mode,
            take_lane_override: None,
            take_lane_pinned: false,
            take_lane_locked: false,
            plugin_graph_json: data.plugin_graph_json.clone(),
            grouped_clips: data
                .grouped_clips
                .iter()
                .map(|child| {
                    Self::audio_clip_from_data(child, max_length_samples, source_length_samples)
                })
                .collect(),
            layers: data
                .layers
                .iter()
                .map(|layer| crate::state::AudioClipLayer {
                    id: layer.id.clone(),
                    name: layer.name.clone(),
                    role: layer.role.clone(),
                    color: layer.color,
                    kind: layer.kind.clone(),
                    muted: layer.muted,
                    solo: layer.solo,
                    donor_point_indices: layer.donor_point_indices.clone(),
                    clip: {
                        let mut layer_clip = Self::audio_clip_from_data(
                            &layer.clip,
                            max_length_samples,
                            source_length_samples,
                        );
                        let start_delta = data.start as i128 - layer.clip.start as i128;
                        layer_clip.offset = if start_delta >= 0 {
                            layer.clip.offset.saturating_add(start_delta as usize)
                        } else {
                            layer
                                .clip
                                .offset
                                .saturating_sub(start_delta.unsigned_abs() as usize)
                        };
                        layer_clip.start = data.start;
                        layer_clip.length = data.length;
                        layer_clip
                    },
                })
                .collect(),
            content_kind: data.content_kind,
            layer_manifest: data.layer_manifest.clone(),
        };
        clip.normalize_group_children();
        for layer in &mut clip.layers {
            layer.clip.gain_db = 0.0;
            layer.clip.fade_enabled = false;
            layer.clip.fade_in_samples = 0;
            layer.clip.fade_out_samples = 0;
        }
        clip
    }

    pub(crate) fn midi_clip_to_data(
        clip: &crate::state::MIDIClip,
    ) -> maolan_engine::message::MidiClipData {
        maolan_engine::message::MidiClipData {
            id: clip.id.clone(),
            name: clip.name.clone(),
            start: clip.start,
            length: clip.length,
            offset: clip.offset,
            input_channel: clip.input_channel,
            muted: clip.muted,
            reversed: clip.reversed,
            groove: clip.groove.clone(),
            grouped_clips: clip
                .grouped_clips
                .iter()
                .map(Self::midi_clip_to_data)
                .collect(),
        }
    }

    pub(crate) fn midi_clip_from_data(
        data: &maolan_engine::message::MidiClipData,
        max_length_samples: usize,
    ) -> crate::state::MIDIClip {
        let mut clip = crate::state::MIDIClip {
            id: data.id.clone(),
            name: data.name.clone(),
            start: data.start,
            length: data.length,
            offset: data.offset,
            input_channel: data.input_channel,
            muted: data.muted,
            reversed: data.reversed,
            groove: data.groove.clone(),
            max_length_samples,
            take_lane_override: None,
            take_lane_pinned: false,
            take_lane_locked: false,
            grouped_clips: data
                .grouped_clips
                .iter()
                .map(|child| Self::midi_clip_from_data(child, max_length_samples))
                .collect(),
        };
        clip.normalize_group_children();
        clip
    }

    pub(crate) fn audio_clip_add_action(
        &self,
        clip_id: &str,
        track_name: &str,
        clip: &crate::state::AudioClip,
        start: usize,
        length: usize,
    ) -> maolan_engine::message::Action {
        let content_kind = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .find(|track| track.name == track_name)
            .map(|track| track.pitch_content_kind)
            .unwrap_or_default();
        maolan_engine::message::Action::ApplyGroupedActions(vec![
            maolan_engine::message::Action::TrackSetContentKind {
                track_name: track_name.to_string(),
                content_kind,
            },
            maolan_engine::message::Action::AddClip {
                clip_id: clip_id.to_string(),
                name: clip.name.clone(),
                track_name: track_name.to_string(),
                start,
                length,
                offset: clip.offset,
                input_channel: clip.input_channel,
                muted: clip.muted,
                reversed: clip.reversed,
                groove: clip.groove.clone(),
                gain_db: clip.gain_db,
                peaks_file: clip.peaks_file.clone(),
                kind: Kind::Audio,
                fade_enabled: clip.fade_enabled,
                fade_in_samples: clip.fade_in_samples,
                fade_out_samples: clip.fade_out_samples,
                source_name: clip.pitch_correction_source_name.clone(),
                source_offset: clip.pitch_correction_source_offset,
                source_length: clip.pitch_correction_source_length,
                preview_name: clip.pitch_correction_preview_name.clone(),
                pitch_correction_points: clip
                    .pitch_correction_points
                    .iter()
                    .map(|point| maolan_engine::message::PitchCorrectionPointData {
                        note_id: point.note_id,
                        start_sample: point.start_sample,
                        length_samples: point.length_samples,
                        detected_midi_pitch: point.detected_midi_pitch,
                        target_midi_pitch: point.target_midi_pitch,
                        clarity: point.clarity,
                    })
                    .collect(),
                pitch_correction_frame_likeness: clip.pitch_correction_frame_likeness,
                pitch_correction_inertia_ms: clip.pitch_correction_inertia_ms,
                pitch_correction_formant_compensation: clip.pitch_correction_formant_compensation,
                pitch_correction_detector: clip.pitch_correction_detector,
                pitch_correction_mode: clip.pitch_correction_mode,
                plugin_graph_json: clip.plugin_graph_json.clone(),
            },
        ])
    }

    pub(crate) fn midi_clip_add_action(
        clip_id: &str,
        track_name: &str,
        clip: &crate::state::MIDIClip,
        start: usize,
        length: usize,
    ) -> maolan_engine::message::Action {
        maolan_engine::message::Action::AddClip {
            clip_id: clip_id.to_string(),
            name: clip.name.clone(),
            track_name: track_name.to_string(),
            start,
            length,
            offset: clip.offset,
            input_channel: clip.input_channel,
            muted: clip.muted,
            reversed: clip.reversed,
            groove: clip.groove.clone(),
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
            pitch_correction_detector: Default::default(),
            pitch_correction_mode: Default::default(),
            plugin_graph_json: None,
        }
    }

    pub(in crate::gui) fn clip_name_with_incremented_suffix(name: &str) -> String {
        let path = std::path::Path::new(name);
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or(name);
        let extension = path.extension().and_then(|extension| extension.to_str());
        let digit_start = stem
            .char_indices()
            .rev()
            .find_map(|(idx, ch)| (!ch.is_ascii_digit()).then_some(idx + ch.len_utf8()))
            .unwrap_or(0);
        let next_stem = if digit_start < stem.len() {
            let prefix = &stem[..digit_start];
            let number = stem[digit_start..].parse::<usize>().unwrap_or(0);
            format!("{prefix}{}", number.saturating_add(1))
        } else {
            format!("{stem}_1")
        };

        let mut file_name = next_stem;
        if let Some(extension) = extension {
            file_name.push('.');
            file_name.push_str(extension);
        }
        parent
            .map(|parent| parent.join(&file_name).to_string_lossy().to_string())
            .unwrap_or(file_name)
    }

    pub(in crate::gui) fn unique_clip_name_from_used(
        base_name: &str,
        used_names: &HashSet<String>,
    ) -> String {
        let mut candidate = Self::clip_name_with_incremented_suffix(base_name);
        while used_names.contains(&candidate) {
            candidate = Self::clip_name_with_incremented_suffix(&candidate);
        }
        candidate
    }

    pub(in crate::gui) fn clip_file_name_for_rename(
        kind: Kind,
        old_name: &str,
        new_name: &str,
    ) -> String {
        match kind {
            Kind::Audio => format!("audio/{}.wav", new_name),
            Kind::MIDI => {
                let ext = std::path::Path::new(old_name)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .filter(|ext| ext == "mid" || ext == "midi")
                    .unwrap_or_else(|| "mid".to_string());
                format!("midi/{}.{}", new_name, ext)
            }
        }
    }

    pub(in crate::gui) fn resolve_session_clip_path(
        &self,
        name: &str,
    ) -> Option<std::path::PathBuf> {
        let path = std::path::Path::new(name);
        if path.is_absolute() {
            Some(path.to_path_buf())
        } else {
            self.session_dir.as_ref().map(|session| session.join(path))
        }
    }

    pub(in crate::gui) fn copy_clip_backing_file_if_present(
        &self,
        old_name: &str,
        new_name: &str,
    ) -> io::Result<()> {
        let Some(old_path) = self.resolve_session_clip_path(old_name) else {
            return Ok(());
        };
        let Some(new_path) = self.resolve_session_clip_path(new_name) else {
            return Ok(());
        };
        if old_path == new_path || !old_path.exists() || new_path.exists() {
            return Ok(());
        }
        if let Some(parent) = new_path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(old_path, new_path).map(|_| ())
    }

    pub(in crate::gui) fn clip_identity_context(
        &self,
        track_name: &str,
        clip_index: usize,
        kind: Kind,
    ) -> Option<(String, String, usize, HashSet<String>)> {
        let state = self.state.read().expect("state lock poisoned");
        let mut id = None;
        let mut name = None;
        let mut matching_id_count = 0usize;
        let mut used_names = HashSet::new();

        for track in &state.tracks {
            match kind {
                Kind::Audio => {
                    for (idx, clip) in track.audio.clips.iter().enumerate() {
                        used_names.insert(clip.name.clone());
                        if track.name == track_name && idx == clip_index {
                            id = Some(clip.id.clone());
                            name = Some(clip.name.clone());
                        }
                    }
                }
                Kind::MIDI => {
                    for (idx, clip) in track.midi.clips.iter().enumerate() {
                        used_names.insert(clip.name.clone());
                        if track.name == track_name && idx == clip_index {
                            id = Some(clip.id.clone());
                            name = Some(clip.name.clone());
                        }
                    }
                }
            }
        }

        let id = id?;
        let name = name?;
        for track in &state.tracks {
            matching_id_count += match kind {
                Kind::Audio => track
                    .audio
                    .clips
                    .iter()
                    .filter(|clip| clip.id == id)
                    .count(),
                Kind::MIDI => track.midi.clips.iter().filter(|clip| clip.id == id).count(),
            };
        }
        matching_id_count += match kind {
            Kind::Audio => state
                .unused_audio_clips
                .iter()
                .filter(|clip| clip.id == id)
                .count(),
            Kind::MIDI => state
                .unused_midi_clips
                .iter()
                .filter(|clip| clip.id == id)
                .count(),
        };

        Some((id, name, matching_id_count, used_names))
    }

    pub(in crate::gui) fn action_with_clip_identity_fork(&self, action: Action) -> Action {
        self.action_with_clip_identity_fork_impl(action, false)
    }

    pub(in crate::gui) fn action_with_confirmed_clip_length_change(
        &self,
        action: Action,
    ) -> Action {
        self.action_with_clip_identity_fork_impl(action, true)
    }

    pub(in crate::gui) fn action_with_clip_identity_fork_impl(
        &self,
        action: Action,
        confirmed_length_change: bool,
    ) -> Action {
        if let Action::ApplyGroupedActions(actions) = action {
            let mut forked_actions = Vec::new();
            for action in actions {
                match self.action_with_clip_identity_fork(action) {
                    Action::ApplyGroupedActions(actions) => forked_actions.extend(actions),
                    action => forked_actions.push(action),
                }
            }
            return Action::ApplyGroupedActions(forked_actions);
        }

        let Some((track_name, clip_index, kind, length_change, rename_name)) = (match &action {
            Action::SetClipBounds {
                track_name,
                clip_index,
                kind,
                length,
                ..
            } => Some((track_name.clone(), *clip_index, *kind, Some(*length), None)),
            Action::RenameClip {
                track_name,
                clip_index,
                kind,
                new_name,
            } => Some((
                track_name.clone(),
                *clip_index,
                *kind,
                None,
                Some(new_name.clone()),
            )),
            Action::ModifyMidiNotes {
                track_name,
                clip_index,
                ..
            }
            | Action::ModifyMidiControllers {
                track_name,
                clip_index,
                ..
            }
            | Action::DeleteMidiControllers {
                track_name,
                clip_index,
                ..
            }
            | Action::InsertMidiControllers {
                track_name,
                clip_index,
                ..
            }
            | Action::DeleteMidiNotes {
                track_name,
                clip_index,
                ..
            }
            | Action::InsertMidiNotes {
                track_name,
                clip_index,
                ..
            } => Some((track_name.clone(), *clip_index, Kind::MIDI, None, None)),
            _ => None,
        }) else {
            return action;
        };

        let Some((_old_id, old_name, matching_id_count, used_names)) =
            self.clip_identity_context(&track_name, clip_index, kind)
        else {
            return action;
        };
        if matching_id_count <= 1 {
            return action;
        }
        if let Some(new_length) = length_change
            && !confirmed_length_change
        {
            let old_length = {
                let state = self.state.read().expect("state lock poisoned");
                state
                    .tracks
                    .iter()
                    .find(|track| track.name == track_name)
                    .and_then(|track| match kind {
                        Kind::Audio => track.audio.clips.get(clip_index).map(|clip| clip.length),
                        Kind::MIDI => track.midi.clips.get(clip_index).map(|clip| clip.length),
                    })
            };
            if old_length.is_some_and(|old_length| old_length == new_length.max(1)) {
                return action;
            }
        }

        let new_name = rename_name
            .as_deref()
            .map(|new_name| Self::clip_file_name_for_rename(kind, &old_name, new_name))
            .unwrap_or_else(|| Self::unique_clip_name_from_used(&old_name, &used_names));
        if let Err(err) = self.copy_clip_backing_file_if_present(&old_name, &new_name) {
            self.state.write().expect("state lock poisoned").message =
                format!("Failed to fork clip backing file '{}': {err}", old_name);
            return action;
        }

        let identity_action = Action::SetClipIdentity {
            track_name,
            kind,
            clip_index,
            new_id: crate::state::generate_clip_id(),
            new_name,
        };

        if rename_name.is_some() {
            identity_action
        } else {
            Action::ApplyGroupedActions(vec![identity_action, action])
        }
    }

    #[allow(dead_code)]
    pub(in crate::gui) fn open_clip_plugin_view(
        &mut self,
        track_name: String,
        clip_idx: usize,
    ) -> Task<Message> {
        let (graph_json, track_audio_ins, track_audio_outs, vst3_plugins, clap_plugins) = {
            let state = self.state.read().expect("state lock poisoned");
            let track = state.tracks.iter().find(|track| track.name == track_name);
            let graph_json = track
                .and_then(|track| track.audio.clips.get(clip_idx))
                .and_then(|clip| clip.plugin_graph_json.clone());
            let (track_audio_ins, track_audio_outs) = track
                .map(|track| (track.audio.ins, track.audio.outs))
                .unwrap_or((0, 0));
            (
                graph_json,
                track_audio_ins,
                track_audio_outs,
                state.vst3_plugins.clone(),
                state.clap_plugins.clone(),
            )
        };
        #[cfg(unix)]
        let (plugins, connections) = {
            let lv2_plugins = self
                .state
                .read()
                .expect("state lock poisoned")
                .lv2_plugins
                .clone();
            #[cfg(target_os = "macos")]
            let au_plugins = self
                .state
                .read()
                .expect("state lock poisoned")
                .au_plugins
                .clone();
            #[cfg(not(target_os = "macos"))]
            let au_plugins = [];
            Self::plugin_graph_snapshot_from_json(
                graph_json.as_ref(),
                &lv2_plugins,
                &vst3_plugins,
                &clap_plugins,
                &au_plugins,
            )
        };
        #[cfg(not(unix))]
        let (plugins, connections) = Self::plugin_graph_snapshot_from_json(
            graph_json.as_ref(),
            &vst3_plugins,
            &clap_plugins,
        );
        let target_track_name = track_name.clone();
        let mut state = self.state.write().expect("state lock poisoned");
        state.view = crate::state::View::TrackPlugins;
        state.plugin_graph_track = Some(track_name.clone());
        state.plugin_graph_clip = Some(crate::state::PluginGraphClipTarget {
            track_name,
            clip_idx,
        });
        Self::reset_track_plugin_view_state(&mut state);
        state.plugin_graph_plugins = plugins.clone();
        state.plugin_graph_connections = connections;
        let track_positions = state
            .plugin_graph_plugin_positions
            .entry(target_track_name.clone())
            .or_default();
        for (idx, plugin) in plugins.iter().enumerate() {
            let fallback = maolan_widgets::iced::Point::new(200.0 + idx as f32 * 180.0, 220.0);
            track_positions
                .entry(plugin.instance_id)
                .or_insert(fallback);
        }
        if graph_json.is_none()
            && let Some(track) = state
                .tracks
                .iter_mut()
                .find(|track| track.name == target_track_name)
            && let Some(clip) = track.audio.clips.get_mut(clip_idx)
        {
            let graph_json =
                Self::clip_plugin_graph_json_or_default(None, track_audio_ins, track_audio_outs);
            clip.plugin_graph_json = Some(graph_json.clone());
            return self.send(Action::SetClipPluginGraphJson {
                track_name: target_track_name,
                clip_index: clip_idx,
                plugin_graph_json: Some(graph_json),
            });
        }
        Task::none()
    }
}
