use super::*;

impl Maolan {
    pub(super) fn handle_transforms(&mut self, message: Message) -> PianoDispatch {
        if !matches!(
            message,
            Message::PianoSetMpeValue { .. }
                | Message::PianoInsertMpePoints { .. }
                | Message::PianoDeleteMpePoints { .. }
                | Message::PianoQuantizeSelectedNotes
                | Message::PianoScaleSelectedNotes
                | Message::PianoChordSelectedNotes
                | Message::PianoLegatoSelectedNotes
                | Message::PianoVelocityShapeSelectedNotes
                | Message::PianoHumanizeSelectedNotes
                | Message::PianoGrooveSelectedNotes
                | Message::PianoHumanizeTimeAmountChanged(..)
                | Message::PianoHumanizeVelocityAmountChanged(..)
                | Message::PianoGrooveAmountChanged(..)
                | Message::PianoScaleRootSelected(..)
                | Message::PianoScaleSelected(..)
                | Message::PianoScaleChordSelected(..)
                | Message::PianoHideOutOfScale(..)
                | Message::PianoShowNoteNames(..)
                | Message::PianoVelocityShapeAmountChanged(..)
                | Message::MidiClipPreviewLoaded { .. }
                | Message::OpenMidiPiano { .. }
        ) {
            return PianoDispatch::Unhandled(Box::new(message));
        }
        PianoDispatch::Task(self.handle_transforms_matched(message))
    }

    fn handle_transforms_matched(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::PianoSetMpeValue {
                note_index,
                lane,
                point_index,
                value,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let Some(piano) = state.piano.as_mut() else {
                    return Task::none();
                };
                let Some(note) = piano.notes.get_mut(note_index) else {
                    return Task::none();
                };
                let value_max = if matches!(lane, crate::message::PianoControllerLane::MpePitchBend)
                {
                    16383
                } else {
                    127
                };
                let clamped = (value as usize).min(value_max) as u16;
                let old_note = piano_note_to_engine(&*note);
                {
                    let curve = match lane {
                        crate::message::PianoControllerLane::MpePitchBend => {
                            &mut note.mpe.pitch_bend
                        }
                        crate::message::PianoControllerLane::MpePressure => &mut note.mpe.pressure,
                        crate::message::PianoControllerLane::MpeTimbre => &mut note.mpe.timbre,
                        _ => return Task::none(),
                    };
                    let Some(point) = curve.points.get_mut(point_index) else {
                        return Task::none();
                    };
                    if point.value == clamped {
                        return Task::none();
                    }
                    point.value = clamped;
                }
                let new_note = piano_note_to_engine(&*note);
                let track_name = piano.track_idx.clone();
                let clip_idx = piano.clip_index;
                drop(state);
                return self.send(Action::ModifyMidiNotes {
                    track_name,
                    clip_index: clip_idx,
                    note_indices: vec![note_index],
                    new_notes: vec![new_note],
                    old_notes: vec![old_note],
                });
            }
            Message::PianoInsertMpePoints {
                note_index,
                lane,
                points,
            } => {
                if points.is_empty() {
                    return Task::none();
                }
                let mut state = self.state.write().expect("state lock poisoned");
                let Some(piano) = state.piano.as_mut() else {
                    return Task::none();
                };
                let Some(note) = piano.notes.get_mut(note_index) else {
                    return Task::none();
                };
                let old_note = piano_note_to_engine(&*note);
                let value_max = if matches!(lane, crate::message::PianoControllerLane::MpePitchBend)
                {
                    16383
                } else {
                    127
                };
                {
                    let curve = match lane {
                        crate::message::PianoControllerLane::MpePitchBend => {
                            &mut note.mpe.pitch_bend
                        }
                        crate::message::PianoControllerLane::MpePressure => &mut note.mpe.pressure,
                        crate::message::PianoControllerLane::MpeTimbre => &mut note.mpe.timbre,
                        _ => return Task::none(),
                    };
                    for mut point in points {
                        point.value = (point.value as usize).min(value_max) as u16;
                        curve.points.push(point);
                    }
                    curve.points.sort_unstable_by_key(|p| p.sample_offset);
                }
                let new_note = piano_note_to_engine(&*note);
                let track_name = piano.track_idx.clone();
                let clip_idx = piano.clip_index;
                drop(state);
                return self.send(Action::ModifyMidiNotes {
                    track_name,
                    clip_index: clip_idx,
                    note_indices: vec![note_index],
                    new_notes: vec![new_note],
                    old_notes: vec![old_note],
                });
            }
            Message::PianoDeleteMpePoints {
                note_index,
                lane,
                point_indices,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let Some(piano) = state.piano.as_mut() else {
                    return Task::none();
                };
                let Some(note) = piano.notes.get_mut(note_index) else {
                    return Task::none();
                };
                let old_note = piano_note_to_engine(&*note);
                let old_len = match lane {
                    crate::message::PianoControllerLane::MpePitchBend => {
                        old_note.mpe.pitch_bend.points.len()
                    }
                    crate::message::PianoControllerLane::MpePressure => {
                        old_note.mpe.pressure.points.len()
                    }
                    crate::message::PianoControllerLane::MpeTimbre => {
                        old_note.mpe.timbre.points.len()
                    }
                    _ => return Task::none(),
                };
                {
                    let curve = match lane {
                        crate::message::PianoControllerLane::MpePitchBend => {
                            &mut note.mpe.pitch_bend
                        }
                        crate::message::PianoControllerLane::MpePressure => &mut note.mpe.pressure,
                        crate::message::PianoControllerLane::MpeTimbre => &mut note.mpe.timbre,
                        _ => return Task::none(),
                    };
                    let mut indices = point_indices.clone();
                    indices.sort_unstable();
                    indices.dedup();
                    for idx in indices.into_iter().rev() {
                        if idx < curve.points.len() {
                            curve.points.remove(idx);
                        }
                    }
                    if curve.points.len() == old_len {
                        return Task::none();
                    }
                }
                let new_note = piano_note_to_engine(&*note);
                let track_name = piano.track_idx.clone();
                let clip_idx = piano.clip_index;
                drop(state);
                return self.send(Action::ModifyMidiNotes {
                    track_name,
                    clip_index: clip_idx,
                    note_indices: vec![note_index],
                    new_notes: vec![new_note],
                    old_notes: vec![old_note],
                });
            }
            Message::PianoQuantizeSelectedNotes => {
                let interval = self
                    .timing
                    .snap_interval_samples(
                        self.transport.samples_per_beat(&self.state),
                        self.transport.samples_per_bar(&self.state),
                    )
                    .max(1);
                return self.selected_piano_notes_edit(move |_idx, note| {
                    let snapped_start =
                        ((note.start_sample.saturating_add(interval / 2)) / interval) * interval;
                    let end_sample = note.start_sample.saturating_add(note.length_samples);
                    let mut snapped_end =
                        ((end_sample.saturating_add(interval / 2)) / interval) * interval;
                    let mut out = note.clone();
                    if snapped_end <= snapped_start {
                        snapped_end = snapped_start.saturating_add(interval);
                    }
                    out.start_sample = snapped_start;
                    out.length_samples = snapped_end.saturating_sub(snapped_start).max(1);
                    out
                });
            }
            Message::PianoScaleSelectedNotes => {
                let (root, scale) = {
                    let state = self.state.read().expect("state lock poisoned");
                    (state.piano_scale_root.semitone(), state.piano_scale)
                };
                return self.selected_piano_notes_edit(move |_idx, note| {
                    let mut out = note.clone();
                    out.pitch = Self::nearest_scale_pitch(note.pitch, root, scale);
                    out
                });
            }
            Message::PianoChordSelectedNotes => {
                let chord_kind = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .piano_chord_kind;
                let state = self.state.write().expect("state lock poisoned");
                let selected: Vec<usize> = {
                    let mut v: Vec<usize> = state.piano_selected_notes.iter().copied().collect();
                    v.sort_unstable();
                    v
                };
                if selected.is_empty() {
                    return Task::none();
                }
                let Some(piano) = state.piano.as_ref() else {
                    return Task::none();
                };
                let track_name = piano.track_idx.clone();
                let clip_index = piano.clip_index;
                let mut existing = std::collections::HashSet::<(usize, usize, u8, u8)>::new();
                for note in &piano.notes {
                    existing.insert((
                        note.start_sample,
                        note.length_samples,
                        note.pitch,
                        note.channel,
                    ));
                }
                let mut to_insert: Vec<(usize, maolan_engine::message::MidiNoteData)> = Vec::new();
                let mut next_index = piano.notes.len();
                for idx in selected {
                    let Some(note) = piano.notes.get(idx) else {
                        continue;
                    };
                    for interval in chord_kind.intervals() {
                        let pitch = note.pitch.saturating_add(*interval).min(127);
                        let key = (note.start_sample, note.length_samples, pitch, note.channel);
                        if existing.contains(&key) {
                            continue;
                        }
                        existing.insert(key);
                        to_insert.push((
                            next_index,
                            maolan_engine::message::MidiNoteData {
                                start_sample: note.start_sample,
                                length_samples: note.length_samples,
                                pitch,
                                velocity: note.velocity,
                                channel: note.channel,
                                mpe: Default::default(),
                            },
                        ));
                        next_index = next_index.saturating_add(1);
                    }
                }
                drop(state);
                if to_insert.is_empty() {
                    return Task::none();
                }
                return self.send(Action::InsertMidiNotes {
                    track_name,
                    clip_index,
                    notes: to_insert,
                });
            }
            Message::PianoLegatoSelectedNotes => {
                let state = self.state.read().expect("state lock poisoned");
                let Some(piano) = state.piano.as_ref() else {
                    return Task::none();
                };
                let mut selected: Vec<usize> = state.piano_selected_notes.iter().copied().collect();
                selected.sort_unstable();
                if selected.is_empty() {
                    return Task::none();
                }
                let mut next_start_by_idx = vec![None; piano.notes.len()];
                for (idx, note) in piano.notes.iter().enumerate() {
                    let next_start = piano
                        .notes
                        .iter()
                        .enumerate()
                        .filter(|(i, n)| {
                            *i != idx
                                && n.channel == note.channel
                                && n.pitch == note.pitch
                                && n.start_sample > note.start_sample
                        })
                        .map(|(_, n)| n.start_sample)
                        .min();
                    next_start_by_idx[idx] = next_start;
                }
                drop(state);
                return self.selected_piano_notes_edit(move |idx, note| {
                    let mut out = note.clone();
                    let next_start = next_start_by_idx.get(idx).and_then(|next| *next);
                    if let Some(next) = next_start {
                        out.length_samples = next.saturating_sub(note.start_sample).max(1);
                    }
                    out
                });
            }
            Message::PianoVelocityShapeSelectedNotes => {
                let amount = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .piano_velocity_shape_amount
                    .clamp(0.0, 1.0);
                let state = self.state.read().expect("state lock poisoned");
                let Some(piano) = state.piano.as_ref() else {
                    return Task::none();
                };
                let mut selected: Vec<(usize, usize)> = state
                    .piano_selected_notes
                    .iter()
                    .copied()
                    .filter_map(|idx| piano.notes.get(idx).map(|n| (idx, n.start_sample)))
                    .collect();
                selected.sort_unstable_by_key(|(_, start)| *start);
                let rank: std::collections::HashMap<usize, usize> = selected
                    .iter()
                    .enumerate()
                    .map(|(i, (idx, _))| (*idx, i))
                    .collect();
                let total = selected.len().max(1);
                drop(state);
                return self.selected_piano_notes_edit(move |idx, note| {
                    let mut out = note.clone();
                    let pos = *rank.get(&idx).unwrap_or(&0);
                    let t = if total <= 1 {
                        0.5
                    } else {
                        pos as f32 / (total.saturating_sub(1)) as f32
                    };
                    let shaped = (35.0 + t * (120.0 - 35.0)).round().clamp(1.0, 127.0) as u8;
                    let blended = (note.velocity as f32
                        + (shaped as f32 - note.velocity as f32) * amount)
                        .round()
                        .clamp(1.0, 127.0) as u8;
                    out.velocity = blended;
                    out
                });
            }
            Message::PianoHumanizeSelectedNotes => {
                let interval = self
                    .timing
                    .snap_interval_samples(
                        self.transport.samples_per_beat(&self.state),
                        self.transport.samples_per_bar(&self.state),
                    )
                    .max(1) as i64;
                let (time_amount, vel_amount) = {
                    let state = self.state.read().expect("state lock poisoned");
                    (
                        state.piano_humanize_time_amount.clamp(0.0, 1.0),
                        state.piano_humanize_velocity_amount.clamp(0.0, 1.0),
                    )
                };
                let max_time_jitter = (((interval / 8).max(1)) as f32 * time_amount).round() as i64;
                let max_vel_jitter = (6.0_f32 * vel_amount).round() as i64;
                return self.selected_piano_notes_edit(move |idx, note| {
                    let mut out = note.clone();
                    let dt =
                        Self::deterministic_note_jitter(idx, note.start_sample, max_time_jitter);
                    let new_start = (note.start_sample as i64 + dt).max(0) as usize;
                    let dv = Self::deterministic_note_jitter(
                        idx ^ 0xA5A5,
                        note.length_samples,
                        max_vel_jitter,
                    ) as i16;
                    let new_vel = (i16::from(note.velocity) + dv).clamp(1, 127) as u8;
                    out.start_sample = new_start;
                    out.velocity = new_vel;
                    out
                });
            }
            Message::PianoGrooveSelectedNotes => {
                let interval = self
                    .timing
                    .snap_interval_samples(
                        self.transport.samples_per_beat(&self.state),
                        self.transport.samples_per_bar(&self.state),
                    )
                    .max(1);
                let amount = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .piano_groove_amount
                    .clamp(0.0, 1.0);
                let swing = (((interval as f32) * 0.22) * amount).round().max(0.0) as usize;
                return self.selected_piano_notes_edit(move |_idx, note| {
                    let straight =
                        ((note.start_sample.saturating_add(interval / 2)) / interval) * interval;
                    let grid = straight / interval;
                    let mut out = note.clone();
                    out.start_sample = if grid % 2 == 1 {
                        straight.saturating_add(swing)
                    } else {
                        straight
                    };
                    out
                });
            }
            Message::PianoHumanizeTimeAmountChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_humanize_time_amount = value.clamp(0.0, 1.0);
            }
            Message::PianoHumanizeVelocityAmountChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_humanize_velocity_amount = value.clamp(0.0, 1.0);
            }
            Message::PianoGrooveAmountChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_groove_amount = value.clamp(0.0, 1.0);
            }
            Message::PianoScaleRootSelected(root) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_scale_root = root;
                state.piano_scale_chord_selection =
                    crate::message::PianoScaleChordSelection::Scale(state.piano_scale);
                if state.piano_hide_out_of_scale {
                    state.reset_piano_row_interaction();
                }
                drop(state);
                return self.sync_piano_scrollbars();
            }
            Message::PianoScaleSelected(scale) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_scale = scale;
                state.piano_scale_chord_selection =
                    crate::message::PianoScaleChordSelection::Scale(scale);
                if state.piano_hide_out_of_scale {
                    state.reset_piano_row_interaction();
                }
                drop(state);
                return self.sync_piano_scrollbars();
            }
            Message::PianoScaleChordSelected(selection) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_scale_chord_selection = selection;
                match selection {
                    crate::message::PianoScaleChordSelection::Scale(scale) => {
                        state.piano_scale = scale;
                        if state.piano_hide_out_of_scale {
                            state.reset_piano_row_interaction();
                        }
                        drop(state);
                        return self.sync_piano_scrollbars();
                    }
                    crate::message::PianoScaleChordSelection::Chord(kind) => {
                        state.piano_chord_kind = kind;
                    }
                }
            }
            Message::PianoHideOutOfScale(hide) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_hide_out_of_scale = hide;
                state.reset_piano_row_interaction();
                drop(state);
                return self.sync_piano_scrollbars();
            }
            Message::PianoShowNoteNames(show) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_show_note_names = show;
            }
            Message::PianoVelocityShapeAmountChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_velocity_shape_amount = value.clamp(0.0, 1.0);
            }
            Message::MidiClipPreviewLoaded {
                ref track_idx,
                clip_idx,
                ref clip_name,
                ref notes,
            } => {
                self.pending.pending_midi_clip_previews.remove(&(
                    track_idx.clone(),
                    clip_idx,
                    clip_name.clone(),
                ));
                let valid = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .tracks
                        .iter()
                        .find(|track| track.name == *track_idx)
                        .and_then(|track| track.midi.clips.get(clip_idx))
                        .is_some_and(|clip| clip.name == *clip_name)
                };
                if valid {
                    self.transport.midi_clip_previews.insert(
                        (track_idx.clone(), clip_idx),
                        std::sync::Arc::new(notes.clone()),
                    );
                }
            }
            Message::OpenMidiPiano {
                ref track_idx,
                clip_idx,
            } => {
                if let Some(clip_length_samples) = {
                    let state = self.state.read().expect("state lock poisoned");
                    if let Some(piano) = &state.piano
                        && piano.track_idx == *track_idx
                        && piano.clip_index == clip_idx
                    {
                        Some(piano.clip_length_samples)
                    } else {
                        None
                    }
                } {
                    let fit_zoom_x = self.piano_fit_clip_zoom_x(clip_length_samples);
                    {
                        let mut state = self.state.write().expect("state lock poisoned");
                        state.piano_zoom_x = fit_zoom_x;
                        state.piano_scroll_x = 0.0;
                        state.view = View::Piano;
                    }
                    return Task::batch(vec![self.sync_piano_scrollbars()]);
                }
                let (clip_name, clip_length, clip_start) = {
                    let state = self.state.read().expect("state lock poisoned");
                    let Some(track) = state.tracks.iter().find(|t| t.name == *track_idx) else {
                        return Task::none();
                    };
                    let Some(clip) = track.midi.clips.get(clip_idx) else {
                        return Task::none();
                    };
                    (clip.name.clone(), clip.length.max(1), clip.start)
                };
                let path = {
                    let clip_path = std::path::PathBuf::from(&clip_name);
                    if clip_path.is_absolute() {
                        clip_path
                    } else if let Some(session) = &self.session_dir {
                        session.join(&clip_name)
                    } else {
                        clip_path
                    }
                };
                match Self::parse_midi_clip_for_piano(
                    &path,
                    self.transport.playback_rate_hz,
                    clip_start,
                ) {
                    Ok((notes, controllers, sysexes, parsed_len)) => {
                        let clip_length_samples = parsed_len.max(clip_length);
                        let fit_zoom_x = self.piano_fit_clip_zoom_x(clip_length_samples);
                        self.transport.midi_clip_previews.insert(
                            (track_idx.clone(), clip_idx),
                            std::sync::Arc::new(notes.clone()),
                        );
                        self.pending.pending_midi_clip_previews.remove(&(
                            track_idx.clone(),
                            clip_idx,
                            clip_name.clone(),
                        ));
                        {
                            let mut state = self.state.write().expect("state lock poisoned");
                            state.piano = Some(PianoData {
                                track_idx: track_idx.clone(),
                                clip_index: clip_idx,
                                clip_start_samples: clip_start,
                                clip_length_samples,
                                notes,
                                controllers,
                                sysexes,
                                midnam_note_names: HashMap::new(),
                            });
                            state.piano_selected_sysex = None;
                            state.piano_sysex_hex_input.clear();
                            state.piano_sysex_panel_open = false;
                            state.piano_sysex_scroll_y = 0.0;
                            state.pitch_correction = None;
                            state.pitch_correction_selected_points.clear();
                            state.pitch_correction_dragging_points = None;
                            state.pitch_correction_selecting_rect = None;
                            state.piano_zoom_x = fit_zoom_x;
                            state.piano_scroll_x = 0.0;
                            state.piano_scroll_y = 0.0;
                            state.view = View::Piano;
                        }
                        {
                            let tasks = vec![
                                self.send(Action::TrackGetClapNoteNames {
                                    track_name: track_idx.clone(),
                                }),
                                self.sync_piano_scrollbars(),
                            ];
                            #[cfg(unix)]
                            {
                                let mut tasks = tasks;
                                tasks.push(self.send(Action::TrackGetLv2Midnam {
                                    track_name: track_idx.clone(),
                                }));
                                return Task::batch(tasks);
                            }
                            #[cfg(not(unix))]
                            return Task::batch(tasks);
                        }
                    }
                    Err(e) => {
                        self.state.write().expect("state lock poisoned").message =
                            format!("Failed to open MIDI clip '{}': {}", clip_name, e);
                    }
                }
            }
            _ => {}
        }
        self.update_children(&message);
        Task::none()
    }
}
