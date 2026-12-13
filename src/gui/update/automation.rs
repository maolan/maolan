use super::*;

impl Maolan {
    pub(in crate::gui) fn queue_pending_graph_automation_queries(
        &mut self,
        track_name: &str,
        plugins: &[PluginGraphPlugin],
    ) -> Vec<Task<Message>> {
        let mut pending_queries: Vec<Task<Message>> = vec![];
        #[cfg(unix)]
        self.queue_pending_lv2_automation_queries(track_name, plugins, &mut pending_queries);
        let pending_vst3_paths: Vec<(String, String)> = self
            .pending
            .pending_add_vst3_automation_paths
            .iter()
            .filter(|(name, _)| name == track_name)
            .cloned()
            .collect();
        for (pending_track, pending_path) in pending_vst3_paths {
            if let Some(instance_id) = plugins
                .iter()
                .find(|plugin| {
                    plugin.format.eq_ignore_ascii_case("VST3")
                        && (plugin.uri == pending_path || plugin.plugin_id == pending_path)
                })
                .map(|plugin| plugin.instance_id)
            {
                self.pending
                    .pending_add_vst3_automation_paths
                    .remove(&(pending_track.clone(), pending_path));
                self.pending
                    .pending_add_vst3_automation_instances
                    .insert((pending_track.clone(), instance_id));
                pending_queries.push(self.send(Action::TrackGetVst3Parameters {
                    track_name: pending_track,
                    instance_id,
                }));
            }
        }
        #[cfg(target_os = "macos")]
        {
            let pending_au_paths: Vec<(String, String)> = self
                .pending
                .pending_add_au_automation_paths
                .iter()
                .filter(|(name, _)| name == track_name)
                .cloned()
                .collect();
            for (pending_track, pending_path) in pending_au_paths {
                if let Some(instance_id) = plugins
                    .iter()
                    .find(|plugin| {
                        plugin.format.eq_ignore_ascii_case("AU")
                            && (plugin.uri == pending_path || plugin.plugin_id == pending_path)
                    })
                    .map(|plugin| plugin.instance_id)
                {
                    self.pending
                        .pending_add_au_automation_paths
                        .remove(&(pending_track.clone(), pending_path));
                    self.pending
                        .pending_add_au_automation_instances
                        .insert((pending_track.clone(), instance_id));
                    pending_queries.push(self.send(Action::TrackGetAuParameters {
                        track_name: pending_track,
                        instance_id,
                    }));
                }
            }
        }
        let pending_paths: Vec<(String, String)> = self
            .pending
            .pending_add_clap_automation_paths
            .iter()
            .filter(|(name, _)| name == track_name)
            .cloned()
            .collect();
        for (pending_track, pending_path) in pending_paths {
            if let Some(instance_id) = plugins
                .iter()
                .find(|plugin| {
                    plugin.format.eq_ignore_ascii_case("CLAP")
                        && (plugin.uri == pending_path || plugin.plugin_id == pending_path)
                })
                .map(|plugin| plugin.instance_id)
            {
                self.pending
                    .pending_add_clap_automation_paths
                    .remove(&(pending_track.clone(), pending_path));
                self.pending
                    .pending_add_clap_automation_instances
                    .insert((pending_track.clone(), instance_id));
                pending_queries.push(self.send(Action::TrackGetClapParameters {
                    track_name: pending_track,
                    instance_id,
                }));
            }
        }
        pending_queries
    }

    #[cfg(unix)]
    pub(in crate::gui) fn queue_pending_lv2_automation_queries(
        &mut self,
        track_name: &str,
        plugins: &[PluginGraphPlugin],
        pending_queries: &mut Vec<Task<Message>>,
    ) {
        let pending_lv2_uris: Vec<(String, String)> = self
            .pending
            .pending_add_lv2_automation_uris
            .iter()
            .filter(|(name, _)| name == track_name)
            .cloned()
            .collect();
        for (pending_track, pending_uri) in pending_lv2_uris {
            if let Some(instance_id) = plugins
                .iter()
                .find(|plugin| {
                    plugin.format.eq_ignore_ascii_case("LV2")
                        && (plugin.uri == pending_uri || plugin.plugin_id == pending_uri)
                })
                .map(|plugin| plugin.instance_id)
            {
                self.pending
                    .pending_add_lv2_automation_uris
                    .remove(&(pending_track.clone(), pending_uri));
                self.pending
                    .pending_add_lv2_automation_instances
                    .insert((pending_track.clone(), instance_id));
                pending_queries.push(self.send(Action::TrackGetLv2PluginControls {
                    track_name: pending_track,
                    instance_id,
                }));
            }
        }
    }

    /// Finishes an in-progress save once all pending graph/state snapshots are done.
    /// Returns a task when the save is delegated to an async helper.
    pub(in crate::gui) fn complete_pending_save(
        &mut self,
        track_name: &str,
    ) -> Option<Task<Message>> {
        if !self.pending.save_ready() {
            return None;
        }
        let path = self.pending.pending_save_path.take()?;
        let is_template = self.pending.pending_save_is_template;
        self.pending.pending_save_is_template = false;
        if path.is_empty() {
            return None;
        }

        if is_template {
            if let Err(e) = self.save_template(path.clone()) {
                self.state.write().expect("state lock poisoned").message =
                    format!("Failed to save template: {}", e);
            } else {
                self.state.write().expect("state lock poisoned").message =
                    "Template saved".to_string();
                let templates = crate::gui::scan_templates();
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .available_templates = templates.clone();
                self.menu.update_templates(templates);
            }
        } else if path.contains("/track_templates/") {
            let save_track_name = self
                .pending
                .pending_save_track_name
                .take()
                .unwrap_or_else(|| track_name.to_string());
            return Some(self.collect_track_template_resources(&save_track_name, path));
        } else if let Err(e) = self.save(path.clone()) {
            self.session_ops.pending_exit_after_save = false;
            self.state.write().expect("state lock poisoned").message =
                format!("Failed to save session: {}", e);
        } else {
            return Some(Task::batch(vec![
                self.send(Action::MarkHistorySavePoint),
                self.send(Action::SetSessionPath(path)),
            ]));
        }
        None
    }

    #[cfg(unix)]
    pub(in crate::gui) fn rename_track_map_entry<T>(
        map: &mut HashMap<String, T>,
        old_name: &str,
        new_name: &str,
    ) {
        if let Some(value) = map.remove(old_name) {
            map.insert(new_name.to_string(), value);
        }
    }

    pub(in crate::gui) fn timing_at_sample(
        state: &crate::state::StateData,
        sample: usize,
    ) -> (f32, u8, u8) {
        let bpm = state
            .tempo_points
            .iter()
            .filter(|p| p.sample <= sample)
            .max_by_key(|p| p.sample)
            .map(|p| p.bpm)
            .unwrap_or(state.tempo)
            .clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM);
        let (num, den) = state
            .time_signature_points
            .iter()
            .filter(|p| p.sample <= sample)
            .max_by_key(|p| p.sample)
            .map(|p| (p.numerator.max(1), p.denominator.max(1)))
            .unwrap_or((
                state.time_signature_num.max(1),
                state.time_signature_denom.max(1),
            ));
        (bpm, num, den)
    }

    pub(in crate::gui) fn selected_piano_notes_edit<F>(&mut self, mut edit: F) -> Task<Message>
    where
        F: FnMut(
            usize,
            &maolan_engine::message::MidiNoteData,
        ) -> maolan_engine::message::MidiNoteData,
    {
        let mut state = self.state.write().expect("state lock poisoned");
        if !matches!(state.view, View::Piano) {
            return Task::none();
        }
        let mut selected_indices: Vec<usize> = state.piano_selected_notes.iter().copied().collect();
        selected_indices.sort_unstable();
        selected_indices.dedup();
        if selected_indices.is_empty() {
            return Task::none();
        }
        let Some(piano) = state.piano.as_mut() else {
            return Task::none();
        };
        let track_name = piano.track_idx.clone();
        let clip_idx = piano.clip_index;

        let mut changed_indices = Vec::new();
        let mut new_notes = Vec::new();
        let mut old_notes = Vec::new();
        for idx in selected_indices {
            let Some(note) = piano.notes.get_mut(idx) else {
                continue;
            };
            let old_note = maolan_engine::message::MidiNoteData {
                start_sample: note.start_sample,
                length_samples: note.length_samples,
                pitch: note.pitch,
                velocity: note.velocity,
                channel: note.channel,
                mpe: mpe_widgets_to_engine(&note.mpe),
            };
            let mut new_note = edit(idx, &old_note);
            if new_note.length_samples == 0 {
                new_note.length_samples = 1;
            }
            if new_note.start_sample == old_note.start_sample
                && new_note.length_samples == old_note.length_samples
                && new_note.pitch == old_note.pitch
                && new_note.velocity == old_note.velocity
                && new_note.channel == old_note.channel
                && new_note.mpe == old_note.mpe
            {
                continue;
            }
            note.start_sample = new_note.start_sample;
            note.length_samples = new_note.length_samples;
            note.pitch = new_note.pitch;
            note.velocity = new_note.velocity;
            note.channel = new_note.channel;
            note.mpe = mpe_engine_to_widgets(&new_note.mpe);
            changed_indices.push(idx);
            new_notes.push(new_note);
            old_notes.push(old_note);
        }
        if changed_indices.is_empty() {
            return Task::none();
        }
        drop(state);
        self.send(Action::ModifyMidiNotes {
            track_name,
            clip_index: clip_idx,
            note_indices: changed_indices,
            new_notes,
            old_notes,
        })
    }

    pub(in crate::gui) fn queue_midi_clip_preview_loads(&mut self) -> Task<Message> {
        let Some(session_dir) = self.session_dir.clone() else {
            return Task::none();
        };
        let mut live = HashMap::<(String, usize), (String, usize)>::new();
        {
            let state = self.state.read().expect("state lock poisoned");
            for track in &state.tracks {
                for (clip_idx, clip) in track.midi.clips.iter().enumerate() {
                    live.insert(
                        (track.name.clone(), clip_idx),
                        (clip.name.clone(), clip.start),
                    );
                }
            }
        }

        self.transport
            .midi_clip_previews
            .retain(|key, _| live.contains_key(key));
        self.pending
            .pending_midi_clip_previews
            .retain(|(track_name, clip_idx, clip_name)| {
                live.get(&(track_name.clone(), *clip_idx))
                    .is_some_and(|(name, _)| name == clip_name)
            });

        let mut tasks = Vec::new();
        for ((track_name, clip_idx), (clip_name, clip_start)) in live {
            self.transport
                .midi_clip_previews
                .remove(&(track_name.clone(), clip_idx));
            let pending_key = (track_name.clone(), clip_idx, clip_name.clone());
            if !self.pending.pending_midi_clip_previews.insert(pending_key) {
                continue;
            }
            let session_dir = session_dir.clone();
            let playback_rate_hz = self.transport.playback_rate_hz;
            let task_clip = clip_name.clone();
            let result_track = track_name.clone();
            let result_clip = clip_name.clone();
            tasks.push(Task::perform(
                async move {
                    let clip_path = std::path::PathBuf::from(&task_clip);
                    let path = if clip_path.is_absolute() {
                        clip_path
                    } else {
                        session_dir.join(&task_clip)
                    };
                    match Self::parse_midi_clip_for_piano(&path, playback_rate_hz, clip_start) {
                        Ok((notes, _, _, _)) => notes,
                        Err(_) => Vec::new(),
                    }
                },
                move |notes| Message::MidiClipPreviewLoaded {
                    track_idx: result_track.clone(),
                    clip_idx,
                    clip_name: result_clip.clone(),
                    notes,
                },
            ));
        }

        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    pub(in crate::gui) fn deterministic_note_jitter(
        seed_a: usize,
        seed_b: usize,
        amplitude: i64,
    ) -> i64 {
        if amplitude <= 0 {
            return 0;
        }
        let mut x = (seed_a as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add((seed_b as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9))
            .wrapping_add(0x94D0_49BB_1331_11EB);
        x ^= x >> 30;
        x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x ^= x >> 27;
        x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^= x >> 31;
        let range = (amplitude as u64).saturating_mul(2).saturating_add(1);
        (x % range) as i64 - amplitude
    }

    pub(in crate::gui) fn nearest_scale_pitch(
        pitch: u8,
        root_semitone: u8,
        scale: PianoScale,
    ) -> u8 {
        let pattern = scale.intervals();
        let mut best = pitch;
        let mut best_dist = i16::MAX;
        for candidate in 0_u8..=127_u8 {
            let rel = (candidate as i16 - root_semitone as i16).rem_euclid(12) as u8;
            if !pattern.contains(&rel) {
                continue;
            }
            let dist = (candidate as i16 - pitch as i16).abs();
            if dist < best_dist || (dist == best_dist && candidate < best) {
                best = candidate;
                best_dist = dist;
            }
        }
        best
    }

    pub(crate) fn automation_key(target: &TrackAutomationTarget) -> Option<AutomationWriteKey> {
        match target {
            TrackAutomationTarget::Volume => Some(AutomationWriteKey::Volume),
            TrackAutomationTarget::Balance => Some(AutomationWriteKey::Balance),
            TrackAutomationTarget::MidiCc { channel, cc } => Some(AutomationWriteKey::MidiCc {
                channel: *channel,
                cc: *cc,
            }),
            TrackAutomationTarget::Lv2Parameter {
                instance_id, index, ..
            } => Some(AutomationWriteKey::Lv2 {
                instance_id: *instance_id,
                index: *index,
            }),
            TrackAutomationTarget::Vst3Parameter {
                instance_id,
                param_id,
            } => Some(AutomationWriteKey::Vst3 {
                instance_id: *instance_id,
                param_id: *param_id,
            }),
            #[cfg(target_os = "macos")]
            TrackAutomationTarget::AuParameter {
                instance_id,
                param_index,
            } => Some(AutomationWriteKey::Au {
                instance_id: *instance_id,
                param_index: *param_index,
            }),
            TrackAutomationTarget::ClapParameter {
                instance_id,
                param_id,
                ..
            } => Some(AutomationWriteKey::Clap {
                instance_id: *instance_id,
                param_id: *param_id,
            }),
            TrackAutomationTarget::MixOsc { .. } => None,
        }
    }

    pub(crate) fn key_has_explicit_gesture_lifecycle(key: AutomationWriteKey) -> bool {
        matches!(key, AutomationWriteKey::Clap { .. })
    }

    pub(in crate::gui) fn record_manual_override(
        &mut self,
        track_name: &str,
        target: TrackAutomationTarget,
        value: f32,
    ) {
        let mode = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|t| t.name == track_name)
                .map(|t| t.automation_mode)
        };
        let Some(mode) = mode else {
            return;
        };
        let Some(key) = Self::automation_key(&target) else {
            return;
        };
        let value = value.clamp(0.0, 1.0);
        match mode {
            TrackAutomationMode::Read | TrackAutomationMode::Write => {}
            TrackAutomationMode::Touch => {
                self.automation
                    .touch_automation_overrides
                    .entry(track_name.to_string())
                    .or_default()
                    .insert(
                        key,
                        TouchAutomationOverride {
                            value,
                            updated_at: Instant::now(),
                        },
                    );
                self.automation
                    .touch_active_keys
                    .entry(track_name.to_string())
                    .or_default()
                    .insert(key);
            }
            TrackAutomationMode::Latch => {
                self.automation
                    .latch_automation_overrides
                    .entry(track_name.to_string())
                    .or_default()
                    .insert(key, value);
            }
        }
    }

    pub(in crate::gui) fn begin_touch_gesture(
        &mut self,
        track_name: &str,
        key: AutomationWriteKey,
    ) {
        let mode = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|t| t.name == track_name)
                .map(|t| t.automation_mode)
        };
        if mode == Some(TrackAutomationMode::Touch) {
            self.automation
                .touch_active_keys
                .entry(track_name.to_string())
                .or_default()
                .insert(key);
        }
    }

    pub(in crate::gui) fn find_clap_target(
        &self,
        track_name: &str,
        instance_id: usize,
        param_id: u32,
    ) -> Option<TrackAutomationTarget> {
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|t| t.name == track_name)?;
        track
            .automation_lanes
            .iter()
            .find_map(|lane| match lane.target {
                TrackAutomationTarget::ClapParameter {
                    instance_id: i,
                    param_id: p,
                    min,
                    max,
                } if i == instance_id && p == param_id => {
                    Some(TrackAutomationTarget::ClapParameter {
                        instance_id: i,
                        param_id: p,
                        min,
                        max,
                    })
                }
                _ => None,
            })
    }

    #[cfg(unix)]
    pub(in crate::gui) fn find_lv2_target(
        &self,
        track_name: &str,
        instance_id: usize,
        index: u32,
    ) -> Option<TrackAutomationTarget> {
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|t| t.name == track_name)?;
        track
            .automation_lanes
            .iter()
            .find_map(|lane| match lane.target {
                TrackAutomationTarget::Lv2Parameter {
                    instance_id: i,
                    index: c,
                    min,
                    max,
                } if i == instance_id && c == index => Some(TrackAutomationTarget::Lv2Parameter {
                    instance_id: i,
                    index: c,
                    min,
                    max,
                }),
                _ => None,
            })
    }

    pub(in crate::gui) fn is_track_frozen(&self, track_name: &str) -> bool {
        let state = self.state.read().expect("state lock poisoned");
        state
            .tracks
            .iter()
            .find(|t| t.name == track_name)
            .is_some_and(|t| t.frozen)
    }
}
