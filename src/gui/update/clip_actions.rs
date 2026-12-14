use super::*;

impl Maolan {
    pub(in crate::gui) fn assign_clip_to_session_slot(
        &mut self,
        track_name: String,
        clip_idx: usize,
        kind: Kind,
    ) -> Task<Message> {
        let (clip_id, scene_index) = {
            let state = self.state.read().expect("state lock poisoned");
            let Some(track) = state.tracks.iter().find(|t| t.name == track_name) else {
                return Task::none();
            };
            let Some(clip_id) = (match kind {
                Kind::Audio => track.audio.clips.get(clip_idx).map(|c| c.id.clone()),
                Kind::MIDI => track.midi.clips.get(clip_idx).map(|c| c.id.clone()),
            }) else {
                return Task::none();
            };
            let Some(scene_index) = state
                .selected_slots
                .iter()
                .find(|(name, _)| name == &track_name)
                .map(|(_, scene_index)| *scene_index)
            else {
                return Task::none();
            };
            (clip_id, scene_index)
        };

        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session.ensure_track_slots(&track_name);
            let Some(slot) = state.session.slot_mut(&track_name, scene_index) else {
                return Task::none();
            };
            slot.clip = Some(crate::state::SlotClipRef {
                clip_id: clip_id.clone(),
                groove: None,
                launch_mode: crate::state::LaunchMode::Toggle,
                launch_quantization: crate::state::LaunchQuantization::Bar,
                loop_enabled: true,
                loop_start_samples: 0,
                loop_end_samples: 0,
            });
            state.message = "Assigned clip to session slot".to_string();
        }

        self.send(Action::TrackSetSessionSlot {
            track_name,
            scene_index,
            clip_id: Some(clip_id),
        })
    }

    pub(in crate::gui) fn split_clip_at_position(&mut self, position: Point) -> Task<Message> {
        let mut result = self.clip_at_position(position);
        if result.is_none() {
            let pps = self.pixels_per_sample().max(1.0e-6);
            let local_x = position.x.max(0.0);
            let state = self.state.read().expect("state lock poisoned");
            let mut y_offset = 0.0f32;
            for track in state.tracks.iter().filter(|t| t.name != METRONOME_TRACK_ID) {
                let track_top = y_offset;
                let track_bottom = y_offset + track.height;
                if position.y < track_top || position.y > track_bottom {
                    y_offset += track.height;
                    continue;
                }
                if let Some((idx, _)) = track.audio.clips.iter().enumerate().find(|(_, clip)| {
                    let cx = clip.start as f32 * pps;
                    let cw = (clip.length as f32 * pps).max(MIN_CLIP_WIDTH_PX);
                    local_x >= cx && local_x <= cx + cw
                }) {
                    result = Some((track.name.clone(), Kind::Audio, idx));
                    break;
                }
                if let Some((idx, _)) = track.midi.clips.iter().enumerate().find(|(_, clip)| {
                    let cx = clip.start as f32 * pps;
                    let cw = (clip.length as f32 * pps).max(MIN_CLIP_WIDTH_PX);
                    local_x >= cx && local_x <= cx + cw
                }) {
                    result = Some((track.name.clone(), Kind::MIDI, idx));
                    break;
                }
                y_offset += track.height;
            }
        }
        let Some((track_name, kind, clip_idx)) = result else {
            return Task::none();
        };
        let pps = self.pixels_per_sample().max(1.0e-6);
        let samples_per_beat = self.transport.samples_per_beat(&self.state);
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        let split_sample = self.timing.snap_sample_to_bar(
            position.x.max(0.0) / pps,
            samples_per_beat,
            samples_per_bar,
        );

        match kind {
            Kind::Audio => {
                let Some(clip) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|t| t.name == track_name)
                    .and_then(|t| t.audio.clips.get(clip_idx))
                    .cloned()
                else {
                    return Task::none();
                };
                let clip_end = clip.start.saturating_add(clip.length);
                if clip.take_lane_locked {
                    self.state.write().expect("state lock poisoned").message =
                        "Cannot split a take-lane locked clip".to_string();
                    return Task::none();
                }
                if clip.is_group() {
                    self.state.write().expect("state lock poisoned").message =
                        "Cannot split a grouped clip".to_string();
                    return Task::none();
                }
                if split_sample <= clip.start || split_sample >= clip_end {
                    return Task::none();
                }
                let left_len = split_sample.saturating_sub(clip.start);
                let right_len = clip_end.saturating_sub(split_sample);
                if left_len == 0 || right_len == 0 {
                    return Task::none();
                }
                let left_fade_in = clip.fade_in_samples.min(left_len / 2);
                let left_fade_out = clip.fade_out_samples.min(left_len / 2);
                let right_fade_in = clip.fade_in_samples.min(right_len / 2);
                let right_fade_out = clip.fade_out_samples.min(right_len / 2);
                let left_key = Self::audio_clip_key(
                    &track_name,
                    &clip.name,
                    clip.start,
                    left_len,
                    clip.offset,
                );
                let right_key = Self::audio_clip_key(
                    &track_name,
                    &clip.name,
                    split_sample,
                    right_len,
                    clip.offset.saturating_add(left_len),
                );
                if !clip.peaks.is_empty() {
                    self.pending
                        .pending_precomputed_peaks
                        .insert(left_key.clone(), clip.peaks.clone());
                    self.pending
                        .pending_precomputed_peaks
                        .insert(right_key.clone(), clip.peaks.clone());
                }
                self.pending.pending_source_lengths.insert(left_key, 0usize);
                self.pending
                    .pending_source_lengths
                    .insert(right_key, 0usize);
                self.state.write().expect("state lock poisoned").message =
                    format!("Split audio clip '{}'", clip.name);
                self.send(Action::ApplyGroupedActions(vec![
                    Action::RemoveClip {
                        track_name: track_name.clone(),
                        kind: Kind::Audio,
                        clip_indices: vec![clip_idx],
                    },
                    Action::AddClip {
                        clip_id: crate::state::generate_clip_id(),
                        name: clip.name.clone(),
                        track_name: track_name.clone(),
                        start: clip.start,
                        length: left_len,
                        offset: clip.offset,
                        input_channel: clip.input_channel,
                        muted: clip.muted,
                        reversed: clip.reversed,
                        groove: clip.groove.clone(),
                        gain_db: clip.gain_db,
                        peaks_file: clip.peaks_file.clone(),
                        kind: Kind::Audio,
                        fade_enabled: clip.fade_enabled,
                        fade_in_samples: left_fade_in,
                        fade_out_samples: left_fade_out,
                        source_name: clip.pitch_correction_source_name.clone(),
                        source_offset: clip.pitch_correction_source_offset,
                        source_length: clip
                            .pitch_correction_source_length
                            .map(|value| value.min(left_len)),
                        preview_name: None,
                        pitch_correction_points: vec![],
                        pitch_correction_frame_likeness: None,
                        pitch_correction_inertia_ms: None,
                        pitch_correction_formant_compensation: None,
                        pitch_correction_detector: Default::default(),
                        pitch_correction_mode: Default::default(),
                        plugin_graph_json: clip.plugin_graph_json.clone(),
                    },
                    Action::AddClip {
                        clip_id: crate::state::generate_clip_id(),
                        name: clip.name,
                        track_name,
                        start: split_sample,
                        length: right_len,
                        offset: clip.offset.saturating_add(left_len),
                        input_channel: clip.input_channel,
                        muted: clip.muted,
                        reversed: clip.reversed,
                        groove: clip.groove.clone(),
                        gain_db: clip.gain_db,
                        peaks_file: clip.peaks_file,
                        kind: Kind::Audio,
                        fade_enabled: clip.fade_enabled,
                        fade_in_samples: right_fade_in,
                        fade_out_samples: right_fade_out,
                        source_name: clip.pitch_correction_source_name,
                        source_offset: clip
                            .pitch_correction_source_offset
                            .map(|value| value.saturating_add(left_len)),
                        source_length: clip
                            .pitch_correction_source_length
                            .map(|value| value.saturating_sub(left_len)),
                        preview_name: None,
                        pitch_correction_points: vec![],
                        pitch_correction_frame_likeness: None,
                        pitch_correction_inertia_ms: None,
                        pitch_correction_formant_compensation: None,
                        pitch_correction_detector: Default::default(),
                        pitch_correction_mode: Default::default(),
                        plugin_graph_json: clip.plugin_graph_json,
                    },
                ]))
            }
            Kind::MIDI => {
                let Some(clip) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|t| t.name == track_name)
                    .and_then(|t| t.midi.clips.get(clip_idx))
                    .cloned()
                else {
                    return Task::none();
                };
                let clip_end = clip.start.saturating_add(clip.length);
                if clip.take_lane_locked {
                    self.state.write().expect("state lock poisoned").message =
                        "Cannot split a take-lane locked clip".to_string();
                    return Task::none();
                }
                if clip.is_group() {
                    self.state.write().expect("state lock poisoned").message =
                        "Cannot split a grouped clip".to_string();
                    return Task::none();
                }
                if split_sample <= clip.start || split_sample >= clip_end {
                    return Task::none();
                }
                let left_len = split_sample.saturating_sub(clip.start);
                let right_len = clip_end.saturating_sub(split_sample);
                if left_len == 0 || right_len == 0 {
                    return Task::none();
                }
                let left_key = Self::audio_clip_key(
                    &track_name,
                    &clip.name,
                    clip.start,
                    left_len,
                    clip.offset,
                );
                let right_key = Self::audio_clip_key(
                    &track_name,
                    &clip.name,
                    split_sample,
                    right_len,
                    clip.offset.saturating_add(left_len),
                );
                self.pending.pending_source_lengths.insert(left_key, 0usize);
                self.pending
                    .pending_source_lengths
                    .insert(right_key, 0usize);
                self.state.write().expect("state lock poisoned").message =
                    format!("Split MIDI clip '{}'", clip.name);
                self.send(Action::ApplyGroupedActions(vec![
                    Action::RemoveClip {
                        track_name: track_name.clone(),
                        kind: Kind::MIDI,
                        clip_indices: vec![clip_idx],
                    },
                    Action::AddClip {
                        clip_id: crate::state::generate_clip_id(),
                        name: clip.name.clone(),
                        track_name: track_name.clone(),
                        start: clip.start,
                        length: left_len,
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
                    },
                    Action::AddClip {
                        clip_id: crate::state::generate_clip_id(),
                        name: clip.name,
                        track_name,
                        start: split_sample,
                        length: right_len,
                        offset: clip.offset.saturating_add(left_len),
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
                    },
                ]))
            }
        }
    }

    pub(in crate::gui) fn create_empty_midi_clip_from_drag(
        &mut self,
        start: Point,
        end: Point,
    ) -> Task<Message> {
        let Some((track_name, input_channel)) = self.midi_lane_at_position(start) else {
            return Task::none();
        };
        let Some(session_root) = self.session_dir.clone() else {
            self.state.write().expect("state lock poisoned").message =
                "Creating MIDI clips requires an opened/saved session".to_string();
            return Task::none();
        };

        let pps = self.pixels_per_sample().max(1.0e-6);
        let x0 = start.x.min(end.x).max(0.0);
        let x1 = start.x.max(end.x).max(0.0);
        let samples_per_beat = self.transport.samples_per_beat(&self.state);
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        let start_sample =
            self.timing
                .snap_sample_to_bar(x0 / pps, samples_per_beat, samples_per_bar);
        let mut end_sample =
            self.timing
                .snap_sample_to_bar(x1 / pps, samples_per_beat, samples_per_bar);
        let min_len = self
            .timing
            .snap_interval_samples(
                self.transport.samples_per_beat(&self.state),
                self.transport.samples_per_bar(&self.state),
            )
            .max(1);
        if end_sample <= start_sample {
            end_sample = start_sample.saturating_add(min_len);
        }
        let length = end_sample.saturating_sub(start_sample).max(min_len);

        let clip_name = match self.create_empty_midi_clip_file(&track_name, &session_root) {
            Ok(name) => name,
            Err(e) => {
                self.state.write().expect("state lock poisoned").message =
                    format!("Failed to create MIDI clip: {e}");
                return Task::none();
            }
        };

        self.send(Action::AddClip {
            clip_id: crate::state::generate_clip_id(),
            name: clip_name,
            track_name,
            start: start_sample,
            length,
            offset: 0,
            input_channel,
            muted: false,
            reversed: false,
            groove: None,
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
        })
    }
}
