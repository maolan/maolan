use super::*;
use crate::message::SnapMode;

impl Maolan {
    pub(super) fn start_audio_editor_engine_preview(&self) -> Task<Message> {
        let Some(preview) = maolan_editor::app::host_preview(&self.audio_editor) else {
            return Task::none();
        };
        Task::perform(
            async move {
                CLIENT
                    .send(EngineMessage::StartAudioPreview {
                        samples: preview.samples,
                        channels: preview.channels,
                        start_sample: preview.start_sample,
                    })
                    .await
            },
            |_| Message::None,
        )
    }

    pub(super) fn stop_audio_editor_engine_preview(&self) -> Task<Message> {
        Task::perform(
            async move { CLIENT.send(EngineMessage::StopAudioPreview).await },
            |_| Message::None,
        )
    }

    pub(super) fn apply_audio_editor_action(
        &mut self,
        action: maolan_editor::app::AudioEditAction,
    ) -> Task<Message> {
        let Some(ctx) = self.audio_editor_clip.clone() else {
            self.info("No audio editor clip is active.");
            return Task::none();
        };

        let summary = {
            let mut state = self.state.write().expect("state lock poisoned");
            state
                .tracks
                .iter_mut()
                .find(|track| track.name == ctx.track_name)
                .and_then(|track| track.audio.clips.get_mut(ctx.clip_idx))
                .map(|clip| {
                    clip.edit_actions.push(action);
                    let summary = maolan_editor::app::summarize_audio_edit_actions(
                        clip.length,
                        &clip.edit_actions,
                    );
                    let fade_enabled = summary.fade_in_samples > 0 || summary.fade_out_samples > 0;
                    clip.fade_enabled = fade_enabled;
                    clip.fade_in_samples =
                        clamp_fade_samples(fade_enabled, summary.fade_in_samples);
                    clip.fade_out_samples =
                        clamp_fade_samples(fade_enabled, summary.fade_out_samples);
                    clip.gain_db = summary.gain_db;
                    clip.reversed = summary.reversed;
                    summary
                })
        };

        let Some(summary) = summary else {
            self.info("Audio editor clip no longer exists.");
            return Task::none();
        };

        self.session_ops.has_unsaved_changes = true;
        let fade_enabled = summary.fade_in_samples > 0 || summary.fade_out_samples > 0;
        let editor_task = maolan_editor::app::update(
            &mut self.audio_editor,
            maolan_editor::app::Message::EditAction(action),
        )
        .map(Message::AudioEditor);
        self.send(Action::ApplyGroupedActions(vec![
            Action::SetClipFade {
                track_name: ctx.track_name.clone(),
                clip_index: ctx.clip_idx,
                kind: Kind::Audio,
                fade_enabled,
                fade_in_samples: clamp_fade_samples(fade_enabled, summary.fade_in_samples),
                fade_out_samples: clamp_fade_samples(fade_enabled, summary.fade_out_samples),
            },
            Action::SetClipGainDb {
                track_name: ctx.track_name.clone(),
                clip_index: ctx.clip_idx,
                kind: Kind::Audio,
                gain_db: summary.gain_db,
            },
            Action::SetClipReversed {
                track_name: ctx.track_name,
                clip_index: ctx.clip_idx,
                kind: Kind::Audio,
                reversed: summary.reversed,
            },
        ]))
        .chain(editor_task)
    }

    pub(super) fn preserve_plugin_graph_states_from_cache(
        track_name: &str,
        state: &crate::state::StateData,
        plugins: &mut [maolan_engine::message::PluginGraphPlugin],
    ) {
        let Some((cached_plugins, _)) = state.plugin_graphs_by_track.get(track_name) else {
            return;
        };

        for plugin in plugins.iter_mut().filter(|plugin| plugin.state.is_none()) {
            if let Some(cached_state) = cached_plugins
                .iter()
                .find(|cached| cached.instance_id == plugin.instance_id)
                .and_then(|cached| cached.state.clone())
            {
                plugin.state = Some(cached_state);
            }
        }
    }

    pub(super) fn piano_timeline_viewport_width(&self) -> f32 {
        (self.size.width
            - TOOLS_STRIP_WIDTH
            - MAIN_SPLIT_SPACING
            - KEYBOARD_WIDTH
            - RIGHT_SCROLL_GUTTER_WIDTH)
            .max(1.0)
    }

    pub(super) fn piano_fit_clip_zoom_x(&self, clip_length_samples: usize) -> f32 {
        let base_pps = self.pixels_per_sample().max(1.0e-6);
        let clip_width_at_zoom_one = clip_length_samples.max(1) as f32 * base_pps;
        (self.piano_timeline_viewport_width() / clip_width_at_zoom_one)
            .clamp(H_ZOOM_MIN, H_ZOOM_MAX)
    }

    pub(super) fn sort_open_piano_notes_like_engine(state: &mut crate::state::StateData) {
        let Some(piano) = state.piano.as_mut() else {
            return;
        };
        if piano.notes.len() < 2 {
            return;
        }

        let mut indexed_notes = piano.notes.drain(..).enumerate().collect::<Vec<_>>();
        indexed_notes.sort_by_key(|(_, note)| (note.start_sample, note.pitch));

        let mut remap = vec![0usize; indexed_notes.len()];
        for (new_idx, (old_idx, _)) in indexed_notes.iter().enumerate() {
            remap[*old_idx] = new_idx;
        }
        piano.notes = indexed_notes.into_iter().map(|(_, note)| note).collect();

        if !state.piano_selected_notes.is_empty() {
            state.piano_selected_notes = state
                .piano_selected_notes
                .iter()
                .filter_map(|idx| remap.get(*idx).copied())
                .collect();
        }
    }

    pub(super) fn midi_paint_interval_samples(
        snap_mode: SnapMode,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> f32 {
        match snap_mode {
            SnapMode::NoSnap | SnapMode::Clips => (samples_per_beat / 4.0).max(1.0),
            _ => snap_mode.interval_samples(samples_per_beat, samples_per_bar),
        }
    }

    pub(super) fn midi_drag_delta_samples(
        snap_mode: SnapMode,
        delta_samples: i64,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> i64 {
        if matches!(snap_mode, SnapMode::NoSnap | SnapMode::Clips) {
            return delta_samples;
        }
        let interval = snap_mode
            .interval_samples(samples_per_beat, samples_per_bar)
            .max(1.0);
        ((delta_samples as f32 / interval).round() * interval) as i64
    }

    pub(super) fn insert_painted_midi_notes_between(
        &mut self,
        raw_start_sample: f32,
        raw_end_sample: f32,
        pitch: u8,
    ) -> Task<Message> {
        let mut state = self.state.write().expect("state lock poisoned");
        let Some(piano) = state.piano.as_ref() else {
            return Task::none();
        };

        let tempo = state.tempo.max(1.0);
        let tsig_num = state.time_signature_num.max(1) as f32;
        let tsig_denom = state.time_signature_denom.max(1) as f32;
        let samples_per_beat =
            (self.transport.playback_rate_hz as f32 * 60.0 / tempo) * (4.0 / tsig_denom);
        let samples_per_bar = samples_per_beat * tsig_num;
        let length_samples = Self::midi_paint_interval_samples(
            self.timing.midi_snap_mode,
            samples_per_beat,
            samples_per_bar,
        ) as usize;
        let interval = length_samples.max(1);
        let min_raw = raw_start_sample.min(raw_end_sample).max(0.0);
        let max_raw = raw_start_sample.max(raw_end_sample).max(0.0);
        let first = if matches!(
            self.timing.midi_snap_mode,
            SnapMode::NoSnap | SnapMode::Clips
        ) {
            ((min_raw / interval as f32).floor() as usize).saturating_mul(interval)
        } else {
            self.timing
                .midi_snap_mode
                .snap_sample(min_raw, samples_per_beat, samples_per_bar)
                .max(0.0) as usize
        };
        let last = if matches!(
            self.timing.midi_snap_mode,
            SnapMode::NoSnap | SnapMode::Clips
        ) {
            ((max_raw / interval as f32).floor() as usize).saturating_mul(interval)
        } else {
            self.timing
                .midi_snap_mode
                .snap_sample(max_raw, samples_per_beat, samples_per_bar)
                .max(0.0) as usize
        };

        let track_name = piano.track_idx.clone();
        let clip_idx = piano.clip_index;
        let insert_base = piano
            .notes
            .len()
            .saturating_add(state.piano_painted_notes.len());
        let existing_notes: std::collections::HashSet<(usize, u8)> = piano
            .notes
            .iter()
            .map(|note| (note.start_sample, note.pitch))
            .collect();
        let mut notes = Vec::new();
        let mut sample = first;
        while sample <= last {
            let key = crate::state::PaintedMidiNoteKey {
                start_sample: sample,
                pitch,
            };
            if !state.piano_painted_notes.contains(&key)
                && !existing_notes.contains(&(sample, pitch))
            {
                let insert_idx = insert_base.saturating_add(notes.len());
                state.piano_painted_notes.insert(key);
                notes.push((
                    insert_idx,
                    maolan_engine::message::MidiNoteData {
                        start_sample: sample,
                        length_samples: interval,
                        pitch,
                        velocity: 100,
                        channel: 0,
                        mpe: Default::default(),
                    },
                ));
            }
            let Some(next) = sample.checked_add(interval) else {
                break;
            };
            if next == sample {
                break;
            }
            sample = next;
        }

        if notes.is_empty() {
            return Task::none();
        }
        drop(state);

        self.send(Action::InsertMidiNotes {
            track_name,
            clip_index: clip_idx,
            notes,
        })
    }

    pub(super) fn insert_stretched_midi_note_between(
        &mut self,
        raw_start_sample: f32,
        raw_end_sample: f32,
        pitch: u8,
    ) -> Task<Message> {
        let state = self.state.read().expect("state lock poisoned");
        let Some(piano) = state.piano.as_ref() else {
            return Task::none();
        };

        let tempo = state.tempo.max(1.0);
        let tsig_num = state.time_signature_num.max(1) as f32;
        let tsig_denom = state.time_signature_denom.max(1) as f32;
        let samples_per_beat =
            (self.transport.playback_rate_hz as f32 * 60.0 / tempo) * (4.0 / tsig_denom);
        let samples_per_bar = samples_per_beat * tsig_num;
        let snap_interval = self
            .timing
            .midi_snap_mode
            .interval_samples(samples_per_beat, samples_per_bar)
            .max(1.0);

        let start_raw = raw_start_sample.min(raw_end_sample).max(0.0);
        let end_raw = raw_start_sample.max(raw_end_sample).max(0.0);
        let start_sample = self
            .timing
            .midi_snap_mode
            .snap_sample(start_raw, samples_per_beat, samples_per_bar)
            .max(0.0) as usize;
        let mut end_sample = self
            .timing
            .midi_snap_mode
            .snap_sample(end_raw, samples_per_beat, samples_per_bar)
            .max(0.0) as usize;
        let min_len = snap_interval as usize;
        if end_sample <= start_sample {
            end_sample = start_sample.saturating_add(min_len);
        }
        let length_samples = end_sample.saturating_sub(start_sample).max(min_len);

        let track_name = piano.track_idx.clone();
        let clip_idx = piano.clip_index;
        let insert_idx = piano.notes.len();
        drop(state);

        self.send(Action::InsertMidiNotes {
            track_name,
            clip_index: clip_idx,
            notes: vec![(
                insert_idx,
                maolan_engine::message::MidiNoteData {
                    start_sample,
                    length_samples,
                    pitch,
                    velocity: 100,
                    channel: 0,
                    mpe: Default::default(),
                },
            )],
        })
    }

    pub(super) fn piano_position_to_raw_sample_and_pitch(
        &self,
        state: &crate::state::StateData,
        position: Point,
    ) -> (f32, u8) {
        let zoom_x = state.piano_zoom_x;
        let zoom_y = state.piano_zoom_y;
        let row_h = ((14.0 * 7.0 / 12.0) * zoom_y).max(1.0);
        let tracks_width = match state.tracks_width {
            Length::Fixed(v) => v,
            _ => 200.0,
        };
        let editor_width = (self.size.width - tracks_width - 3.0).max(1.0);
        let tempo = state.tempo.max(1.0);
        let tsig_num = state.time_signature_num.max(1) as f32;
        let tsig_denom = state.time_signature_denom.max(1) as f32;
        let samples_per_beat =
            (self.transport.playback_rate_hz as f32 * 60.0 / tempo) * (4.0 / tsig_denom);
        let samples_per_bar = samples_per_beat * tsig_num;
        let total_samples = (samples_per_bar * self.ui.zoom_visible_bars).max(1.0);
        let pps = ((editor_width / total_samples) * zoom_x).max(1.0e-6);

        let raw_start_sample = (position.x.max(0.0) / pps).floor().max(0.0);
        let pitch_row = (position.y / row_h).floor();
        let pitch = state.piano_pitch_rows().pitch_at(pitch_row);

        (raw_start_sample, pitch)
    }

    pub(super) fn insert_painted_piano_notes_between(
        &mut self,
        start: Point,
        end: Point,
    ) -> Task<Message> {
        let state = self.state.read().expect("state lock poisoned");
        let (raw_start_sample, pitch) = self.piano_position_to_raw_sample_and_pitch(&state, start);
        let (raw_end_sample, _) = self.piano_position_to_raw_sample_and_pitch(&state, end);
        drop(state);
        self.insert_painted_midi_notes_between(raw_start_sample, raw_end_sample, pitch)
    }

    pub(super) fn insert_stretched_piano_note_between(
        &mut self,
        start: Point,
        end: Point,
    ) -> Task<Message> {
        let state = self.state.read().expect("state lock poisoned");
        let (raw_start_sample, pitch) = self.piano_position_to_raw_sample_and_pitch(&state, start);
        let (raw_end_sample, _) = self.piano_position_to_raw_sample_and_pitch(&state, end);
        drop(state);
        self.insert_stretched_midi_note_between(raw_start_sample, raw_end_sample, pitch)
    }

    pub(super) fn active_workspace_cursor(&self) -> Point {
        let state = self.state.read().expect("state lock poisoned");
        state.editor_cursor.unwrap_or(state.cursor)
    }
}
