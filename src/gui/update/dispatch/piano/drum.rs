use super::*;

impl Maolan {
    pub(super) fn handle_drum(&mut self, message: Message) -> PianoDispatch {
        if !matches!(
            message,
            Message::PianoSelectRectStart { .. }
                | Message::PianoSelectRectDrag { .. }
                | Message::PianoSelectRectEnd
                | Message::PianoCreateNoteStart { .. }
                | Message::PianoCreateNoteDrag { .. }
                | Message::PianoCreateNoteEnd { .. }
                | Message::PianoDeleteSelectedNotes
                | Message::PianoDeleteNotes { .. }
                | Message::DrumNoteSelected(..)
                | Message::DrumNoteDragHover { .. }
                | Message::DrumNoteDragEnd
                | Message::DrumNoteCreate { .. }
                | Message::DrumNoteDelete(..)
                | Message::DrumNoteMove { .. }
                | Message::DrumSelectRectStart { .. }
                | Message::DrumSelectRectDrag { .. }
                | Message::DrumSelectRectEnd
                | Message::PianoDeleteControllers { .. }
        ) {
            return PianoDispatch::Unhandled(Box::new(message));
        }
        PianoDispatch::Task(self.handle_drum_matched(message))
    }

    fn handle_drum_matched(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::PianoSelectRectStart { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if !state.shift {
                    state.piano_selected_notes.clear();
                }
                state.piano_selecting_rect = Some((position, position));
            }
            Message::PianoSelectRectDrag { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some((start, _)) = state.piano_selecting_rect {
                    state.piano_selecting_rect = Some((start, position));

                    let (zoom_x, zoom_y) = if state.piano.is_some() {
                        (state.piano_zoom_x, state.piano_zoom_y)
                    } else {
                        return Task::none();
                    };

                    let tempo = state.tempo.max(1.0);
                    let tsig_num = state.time_signature_num.max(1) as f32;
                    let tsig_denom = state.time_signature_denom.max(1) as f32;
                    let row_h = ((14.0 * 7.0 / 12.0) * zoom_y).max(1.0);
                    let tracks_width = match state.tracks_width {
                        Length::Fixed(v) => v,
                        _ => 200.0,
                    };
                    let editor_width = (self.size.width - tracks_width - 3.0).max(1.0);
                    let samples_per_beat = (self.transport.playback_rate_hz as f32 * 60.0 / tempo)
                        * (4.0 / tsig_denom);
                    let samples_per_bar = samples_per_beat * tsig_num;
                    let total_samples = (samples_per_bar * self.ui.zoom_visible_bars).max(1.0);
                    let pps = ((editor_width / total_samples) * zoom_x).max(1.0e-6);

                    let min_x = start.x.min(position.x);
                    let max_x = start.x.max(position.x);
                    let min_y = start.y.min(position.y);
                    let max_y = start.y.max(position.y);

                    let mut selected = std::collections::HashSet::new();
                    let rows = state.piano_pitch_rows();
                    if let Some(piano) = state.piano.as_ref() {
                        for (idx, note) in piano.notes.iter().enumerate() {
                            let Some(y_idx) = rows.row(note.pitch) else {
                                continue;
                            };
                            let y = y_idx as f32 * row_h + 1.0;
                            let x = note.start_sample as f32 * pps;
                            let w = (note.length_samples as f32 * pps).max(2.0);
                            let h = (row_h - 2.0).max(2.0);

                            if x + w >= min_x && x <= max_x && y + h >= min_y && y <= max_y {
                                selected.insert(idx);
                            }
                        }
                    }
                    state.piano_selected_notes = selected;
                }
            }
            Message::PianoSelectRectEnd => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_selecting_rect = None;
            }
            Message::PianoCreateNoteStart { position, repeat } => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_selected_notes.clear();
                state.piano_creating_note = Some(crate::state::CreatingPianoNote {
                    start_point: position,
                    current_point: position,
                    repeat,
                });
                state.piano_painted_notes.clear();
            }
            Message::PianoCreateNoteDrag { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let Some(mut creating) = state.piano_creating_note else {
                    return Task::none();
                };
                creating.current_point = position;
                state.piano_creating_note = Some(creating);
            }
            Message::PianoCreateNoteEnd { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let creating = state.piano_creating_note.take();
                state.piano_creating_note = None;
                state.piano_painted_notes.clear();
                drop(state);
                let Some(creating) = creating else {
                    return Task::none();
                };
                if creating.repeat {
                    return self.insert_painted_piano_notes_between(creating.start_point, position);
                }
                return self.insert_stretched_piano_note_between(creating.start_point, position);
            }
            Message::PianoDeleteSelectedNotes => {
                let mut state = self.state.write().expect("state lock poisoned");
                let mut selected_indices: Vec<usize> =
                    state.piano_selected_notes.iter().copied().collect();
                selected_indices.sort_unstable();

                if !selected_indices.is_empty()
                    && let Some(piano) = state.piano.as_mut()
                {
                    let track_name = piano.track_idx.clone();
                    let clip_idx = piano.clip_index;
                    let deleted_notes: Vec<(usize, maolan_engine::message::MidiNoteData)> =
                        selected_indices
                            .iter()
                            .filter_map(|&idx| {
                                piano
                                    .notes
                                    .get(idx)
                                    .map(|note| (idx, piano_note_to_engine(note)))
                            })
                            .collect();

                    let note_indices: Vec<usize> = selected_indices.iter().rev().copied().collect();

                    state.piano_selected_notes.clear();
                    drop(state);
                    return self.send(Action::DeleteMidiNotes {
                        track_name,
                        clip_index: clip_idx,
                        note_indices,
                        deleted_notes,
                    });
                }
            }
            Message::PianoDeleteNotes { ref note_indices } => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_dragging_notes = None;
                state.piano_resizing_note = None;
                let mut selected_indices = note_indices.clone();
                selected_indices.sort_unstable();
                selected_indices.dedup();

                if !selected_indices.is_empty()
                    && let Some(piano) = state.piano.as_mut()
                {
                    let track_name = piano.track_idx.clone();
                    let clip_idx = piano.clip_index;
                    let deleted_notes: Vec<(usize, maolan_engine::message::MidiNoteData)> =
                        selected_indices
                            .iter()
                            .filter_map(|&idx| {
                                piano
                                    .notes
                                    .get(idx)
                                    .map(|note| (idx, piano_note_to_engine(note)))
                            })
                            .collect();

                    let note_indices: Vec<usize> = selected_indices.iter().rev().copied().collect();
                    state.piano_selected_notes.clear();
                    drop(state);
                    return self.send(Action::DeleteMidiNotes {
                        track_name,
                        clip_index: clip_idx,
                        note_indices,
                        deleted_notes,
                    });
                }
            }
            Message::DrumNoteSelected(note_index) => {
                let mut state = self.state.write().expect("state lock poisoned");
                if note_index == usize::MAX {
                    state.piano_selected_notes.clear();
                } else if state.shift {
                    if state.piano_selected_notes.contains(&note_index) {
                        state.piano_selected_notes.remove(&note_index);
                    } else {
                        state.piano_selected_notes.insert(note_index);
                    }
                } else if !state.piano_selected_notes.contains(&note_index) {
                    state.piano_selected_notes.clear();
                    state.piano_selected_notes.insert(note_index);
                }
                if note_index != usize::MAX {
                    state.piano_drag_highlight_active = true;
                    state.piano_drag_hovered_note = Some(note_index);
                    let audition = state
                        .piano
                        .as_ref()
                        .and_then(|piano| piano.notes.get(note_index))
                        .map(|note| (note.pitch, note.velocity));
                    drop(state);
                    return self.set_drag_audition_note(audition);
                }
            }
            Message::DrumNoteDragHover { note_index } => {
                let audition = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    state.piano_drag_hovered_note = note_index;
                    note_index.and_then(|index| {
                        state
                            .piano
                            .as_ref()
                            .and_then(|piano| piano.notes.get(index))
                            .map(|note| (note.pitch, note.velocity))
                    })
                };
                return self.set_drag_audition_note(audition);
            }
            Message::DrumNoteDragEnd => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_drag_hovered_note = None;
                state.piano_drag_highlight_active = false;
                drop(state);
                return self.set_drag_audition_note(None);
            }
            Message::DrumNoteCreate {
                start_sample,
                end_sample,
                pitch,
                repeat,
            } => {
                if repeat {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .piano_painted_notes
                        .clear();
                    return self.insert_painted_midi_notes_between(
                        start_sample as f32,
                        end_sample as f32,
                        pitch,
                    );
                }
                return self.insert_stretched_midi_note_between(
                    start_sample as f32,
                    end_sample as f32,
                    pitch,
                );
            }
            Message::DrumNoteDelete(note_index) => {
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    state.piano_drag_hovered_note = None;
                    state.piano_drag_highlight_active = false;
                }
                let stop_audition = self.set_drag_audition_note(None);
                let edit_task = (|| {
                    let mut state = self.state.write().expect("state lock poisoned");
                    if let Some(piano) = state.piano.as_mut() {
                        let track_name = piano.track_idx.clone();
                        let clip_idx = piano.clip_index;
                        if let Some(note) = piano.notes.get(note_index) {
                            let deleted_note = piano_note_to_engine(note);
                            state.piano_selected_notes.clear();
                            drop(state);
                            return self.send(Action::DeleteMidiNotes {
                                track_name,
                                clip_index: clip_idx,
                                note_indices: vec![note_index],
                                deleted_notes: vec![(note_index, deleted_note)],
                            });
                        }
                    }
                    Task::none()
                })();
                return Task::batch(vec![stop_audition, edit_task]);
            }
            Message::DrumNoteMove {
                note_index,
                delta_samples,
                target_pitch,
            } => {
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    state.piano_drag_hovered_note = None;
                    state.piano_drag_highlight_active = false;
                }
                let stop_audition = self.set_drag_audition_note(None);
                let edit_task = (|| {
                    let (
                        track_name,
                        clip_idx,
                        snapped_delta_samples,
                        target_indices,
                        drum_rows,
                        row_delta,
                        copy,
                    ) = {
                        let state = self.state.read().expect("state lock poisoned");
                        let Some(piano) = state.piano.as_ref() else {
                            return Task::none();
                        };
                        let copy = state.copy_modifier();
                        let track_name = piano.track_idx.clone();
                        let clip_idx = piano.clip_index;
                        let tempo = state.tempo.max(1.0);
                        let tsig_num = state.time_signature_num.max(1) as f32;
                        let tsig_denom = state.time_signature_denom.max(1) as f32;
                        let samples_per_beat = (self.transport.playback_rate_hz as f32 * 60.0
                            / tempo)
                            * (4.0 / tsig_denom);
                        let samples_per_bar = samples_per_beat * tsig_num;
                        let snapped_delta_samples = Self::midi_drag_delta_samples(
                            self.timing.midi_snap_mode,
                            delta_samples,
                            samples_per_beat,
                            samples_per_bar,
                        );
                        let target_indices: Vec<usize> = if state.piano_selected_notes.is_empty() {
                            vec![note_index]
                        } else {
                            state.piano_selected_notes.iter().copied().collect()
                        };
                        let mut drum_rows: Vec<u8> = piano
                            .notes
                            .iter()
                            .map(|n| n.pitch)
                            .collect::<std::collections::HashSet<_>>()
                            .into_iter()
                            .collect();
                        for (pitch, _) in crate::consts::gm_drum_map::GM_DRUM_MAP {
                            if !drum_rows.contains(pitch) {
                                drum_rows.push(*pitch);
                            }
                        }
                        for pitch in piano.midnam_note_names.keys() {
                            if !drum_rows.contains(pitch) {
                                drum_rows.push(*pitch);
                            }
                        }
                        if !drum_rows.contains(&target_pitch) {
                            drum_rows.push(target_pitch);
                        }
                        drum_rows.sort();
                        let row_delta = piano
                            .notes
                            .get(note_index)
                            .and_then(|note| {
                                let start_row = drum_rows.iter().position(|&p| p == note.pitch)?;
                                let target_row =
                                    drum_rows.iter().position(|&p| p == target_pitch)?;
                                Some(target_row as isize - start_row as isize)
                            })
                            .unwrap_or(0);
                        (
                            track_name,
                            clip_idx,
                            snapped_delta_samples,
                            target_indices,
                            drum_rows,
                            row_delta,
                            copy,
                        )
                    };

                    let mut state = self.state.write().expect("state lock poisoned");
                    let Some(piano) = state.piano.as_mut() else {
                        return Task::none();
                    };

                    let mut note_indices = Vec::new();
                    let mut new_notes = Vec::new();
                    let mut old_notes = Vec::new();

                    if copy {
                        let insert_base = piano.notes.len();
                        for idx in target_indices {
                            let Some(note) = piano.notes.get(idx) else {
                                continue;
                            };
                            let old_note = piano_note_to_engine(note);
                            let new_start = if snapped_delta_samples < 0 {
                                old_note
                                    .start_sample
                                    .saturating_sub((-snapped_delta_samples) as usize)
                            } else {
                                old_note
                                    .start_sample
                                    .saturating_add(snapped_delta_samples as usize)
                            };
                            let mut new_note = old_note.clone();
                            new_note.start_sample = new_start;
                            if let Some(row_idx) =
                                drum_rows.iter().position(|&p| p == old_note.pitch)
                            {
                                let target_row = (row_idx as isize + row_delta)
                                    .clamp(0, drum_rows.len().saturating_sub(1) as isize)
                                    as usize;
                                new_note.pitch = drum_rows[target_row];
                            }
                            new_notes.push(new_note);
                        }

                        state.piano_selected_notes.clear();
                        drop(state);
                        if !new_notes.is_empty() {
                            let notes = new_notes
                                .into_iter()
                                .enumerate()
                                .map(|(offset, note)| (insert_base + offset, note))
                                .collect();
                            return self.send(Action::InsertMidiNotes {
                                track_name,
                                clip_index: clip_idx,
                                notes,
                            });
                        }
                        return Task::none();
                    }

                    for idx in target_indices {
                        let Some(note) = piano.notes.get(idx) else {
                            continue;
                        };
                        let old_note = piano_note_to_engine(note);
                        let new_start = if snapped_delta_samples < 0 {
                            old_note
                                .start_sample
                                .saturating_sub((-snapped_delta_samples) as usize)
                        } else {
                            old_note
                                .start_sample
                                .saturating_add(snapped_delta_samples as usize)
                        };
                        if let Some(note) = piano.notes.get_mut(idx) {
                            note.start_sample = new_start;
                            if let Some(row_idx) = drum_rows.iter().position(|&p| p == note.pitch) {
                                let target_row = (row_idx as isize + row_delta)
                                    .clamp(0, drum_rows.len().saturating_sub(1) as isize)
                                    as usize;
                                note.pitch = drum_rows[target_row];
                            }
                        }
                        let mut new_note = old_note.clone();
                        new_note.start_sample = new_start;
                        if let Some(row_idx) = drum_rows.iter().position(|&p| p == old_note.pitch) {
                            let target_row = (row_idx as isize + row_delta)
                                .clamp(0, drum_rows.len().saturating_sub(1) as isize)
                                as usize;
                            new_note.pitch = drum_rows[target_row];
                        }

                        note_indices.push(idx);
                        new_notes.push(new_note);
                        old_notes.push(old_note);
                    }

                    drop(state);
                    if !note_indices.is_empty() {
                        return self.send(Action::ModifyMidiNotes {
                            track_name,
                            clip_index: clip_idx,
                            note_indices,
                            new_notes,
                            old_notes,
                        });
                    }
                    Task::none()
                })();
                return Task::batch(vec![stop_audition, edit_task]);
            }
            Message::DrumSelectRectStart { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if !state.shift {
                    state.piano_selected_notes.clear();
                }
                state.piano_selecting_rect = Some((position, position));
            }
            Message::DrumSelectRectDrag { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some((start, _)) = state.piano_selecting_rect {
                    state.piano_selecting_rect = Some((start, position));

                    let (zoom_x, zoom_y) = if state.piano.is_some() {
                        (state.piano_zoom_x, state.piano_zoom_y)
                    } else {
                        return Task::none();
                    };

                    let row_h = (24.0 * zoom_y).max(1.0);
                    let tempo = state.tempo.max(1.0);
                    let tsig_num = state.time_signature_num.max(1) as f32;
                    let tsig_denom = state.time_signature_denom.max(1) as f32;
                    let samples_per_beat = (self.transport.playback_rate_hz as f32 * 60.0 / tempo)
                        * (4.0 / tsig_denom);
                    let samples_per_bar = samples_per_beat * tsig_num;
                    let total_samples = (samples_per_bar * self.ui.zoom_visible_bars).max(1.0);
                    let tracks_width = match state.tracks_width {
                        Length::Fixed(v) => v,
                        _ => 200.0,
                    };
                    let editor_width = (self.size.width - tracks_width - 3.0).max(1.0);
                    let pps = ((editor_width / total_samples) * zoom_x).max(1.0e-6);

                    let min_x = start.x.min(position.x);
                    let max_x = start.x.max(position.x);
                    let min_y = start.y.min(position.y);
                    let max_y = start.y.max(position.y);

                    let mut selected = std::collections::HashSet::new();
                    if let Some(piano) = state.piano.as_ref() {
                        let mut drum_rows: Vec<u8> = piano
                            .notes
                            .iter()
                            .map(|n| n.pitch)
                            .collect::<std::collections::HashSet<_>>()
                            .into_iter()
                            .collect();
                        for (pitch, _) in crate::consts::gm_drum_map::GM_DRUM_MAP {
                            if !drum_rows.contains(pitch) {
                                drum_rows.push(*pitch);
                            }
                        }
                        drum_rows.sort();

                        for (idx, note) in piano.notes.iter().enumerate() {
                            let Some(row_idx) = drum_rows.iter().position(|&p| p == note.pitch)
                            else {
                                continue;
                            };
                            let y = row_idx as f32 * row_h + 1.0;
                            let h = (row_h - 2.0).max(2.0);
                            let x = note.start_sample as f32 * pps;
                            let w = (note.length_samples as f32 * pps).max(2.0);

                            if x + w >= min_x && x <= max_x && y + h >= min_y && y <= max_y {
                                selected.insert(idx);
                            }
                        }
                    }
                    state.piano_selected_notes = selected;
                }
            }
            Message::DrumSelectRectEnd => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_selecting_rect = None;
            }
            Message::PianoDeleteControllers {
                ref controller_indices,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let mut selected_indices = controller_indices.clone();
                selected_indices.sort_unstable();
                selected_indices.dedup();

                if !selected_indices.is_empty()
                    && let Some(piano) = state.piano.as_mut()
                {
                    let track_name = piano.track_idx.clone();
                    let clip_idx = piano.clip_index;
                    let deleted_controllers: Vec<(
                        usize,
                        maolan_engine::message::MidiControllerData,
                    )> = selected_indices
                        .iter()
                        .filter_map(|&idx| {
                            piano.controllers.get(idx).map(|ctrl| {
                                (
                                    idx,
                                    maolan_engine::message::MidiControllerData {
                                        sample: ctrl.sample,
                                        controller: ctrl.controller,
                                        value: ctrl.value,
                                        channel: ctrl.channel,
                                    },
                                )
                            })
                        })
                        .collect();
                    let controller_indices: Vec<usize> =
                        selected_indices.iter().rev().copied().collect();
                    drop(state);
                    return self.send(Action::DeleteMidiControllers {
                        track_name,
                        clip_index: clip_idx,
                        controller_indices,
                        deleted_controllers,
                    });
                }
            }
            _ => {}
        }
        self.update_children(&message);
        Task::none()
    }
}
