use super::*;

impl Maolan {
    pub(super) fn handle_basic(&mut self, message: Message) -> PianoDispatch {
        if !matches!(
            message,
            Message::PianoZoomXChanged(..)
                | Message::PianoTimelineZoomByScroll(..)
                | Message::PianoZoomYChanged(..)
                | Message::PianoScrollChanged { .. }
                | Message::PianoScrollXChanged(..)
                | Message::PianoScrollYChanged(..)
                | Message::PianoSysExScrollYChanged(..)
                | Message::PianoControllerLaneSelected(..)
                | Message::PianoControllerLaneFullHeightToggled
                | Message::MidiEditorViewModeSelected(..)
                | Message::PianoControllerKindSelected(..)
                | Message::PianoVelocityKindSelected(..)
                | Message::PianoRpnKindSelected(..)
                | Message::PianoNrpnKindSelected(..)
                | Message::PianoKeyPressed(..)
                | Message::PianoKeyHover(..)
                | Message::PianoKeyReleased(..)
                | Message::PianoNoteClick { .. }
                | Message::PianoNotesDrag { .. }
                | Message::PianoNotesEndDrag
        ) {
            return PianoDispatch::Unhandled(Box::new(message));
        }
        PianoDispatch::Task(self.handle_basic_matched(message))
    }

    fn handle_basic_matched(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::PianoZoomXChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_zoom_x = value;
                return self.sync_piano_scrollbars();
            }
            Message::PianoTimelineZoomByScroll(delta) if delta.abs() > f32::EPSILON => {
                let factor = 1.12_f32.powf(delta.abs());
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    state.piano_zoom_x = if delta > 0.0 {
                        state.piano_zoom_x * factor
                    } else {
                        state.piano_zoom_x / factor
                    }
                    .clamp(H_ZOOM_MIN, H_ZOOM_MAX);
                }
                return self.sync_piano_scrollbars();
            }
            Message::PianoZoomYChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_zoom_y = value;
                return self.sync_piano_scrollbars();
            }
            Message::PianoScrollChanged { x, y } => {
                let x = x.clamp(0.0, 1.0);
                let y = y.clamp(0.0, 1.0);
                let changed = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let changed = (state.piano_scroll_x - x).abs() > 0.0005
                        || (state.piano_scroll_y - y).abs() > 0.0005;
                    if changed {
                        state.piano_scroll_x = x;
                        state.piano_scroll_y = y;
                    }
                    changed
                };
                if changed {
                    return self.sync_piano_scrollbars();
                }
            }
            Message::PianoScrollXChanged(value) => {
                let x = value.clamp(0.0, 1.0);
                let changed = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let changed = (state.piano_scroll_x - x).abs() > 0.0005;
                    if changed {
                        state.piano_scroll_x = x;
                    }
                    changed
                };
                if changed {
                    return self.sync_piano_scrollbars();
                }
            }
            Message::PianoScrollYChanged(value) => {
                let y = value.clamp(0.0, 1.0);
                let changed = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let changed = (state.piano_scroll_y - y).abs() > 0.0005;
                    if changed {
                        state.piano_scroll_y = y;
                    }
                    changed
                };
                if changed {
                    return self.sync_piano_scrollbars();
                }
            }
            Message::PianoSysExScrollYChanged(value) => {
                let y = value.clamp(0.0, 1.0);
                let changed = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let changed = (state.piano_sysex_scroll_y - y).abs() > 0.0005;
                    if changed {
                        state.piano_sysex_scroll_y = y;
                    }
                    changed
                };
                if changed {
                    return operation::snap_to(
                        Id::new(SYSEX_SCROLL_ID),
                        operation::RelativeOffset {
                            x: None,
                            y: Some(y),
                        },
                    );
                }
            }
            Message::PianoControllerLaneSelected(lane) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane = lane;
                state.piano_sysex_panel_open =
                    matches!(lane, crate::message::PianoControllerLane::SysEx);
            }
            Message::PianoControllerLaneFullHeightToggled => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane_full_height = !state.piano_controller_lane_full_height;
            }
            Message::MidiEditorViewModeSelected(mode) => {
                let state = self.state.read().expect("state lock poisoned");
                if let Some(piano) = state.piano.as_ref() {
                    let track_name = piano.track_idx.clone();
                    drop(state);
                    let mut state = self.state.write().expect("state lock poisoned");
                    if let Some(track) = state.tracks.iter_mut().find(|t| t.name == track_name)
                        && track.midi.editor_view_mode != mode
                    {
                        track.midi.editor_view_mode = mode;
                        self.session_ops.has_unsaved_changes = true;
                    }
                }
            }
            Message::PianoControllerKindSelected(kind) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane = crate::message::PianoControllerLane::Controller;
                state.piano_controller_kind = kind;
                state.piano_sysex_panel_open = false;
            }
            Message::PianoVelocityKindSelected(kind) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane = crate::message::PianoControllerLane::Velocity;
                state.piano_velocity_kind = kind;
                state.piano_sysex_panel_open = false;
            }
            Message::PianoRpnKindSelected(kind) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane = crate::message::PianoControllerLane::Rpn;
                state.piano_rpn_kind = kind;
                state.piano_sysex_panel_open = false;
            }
            Message::PianoNrpnKindSelected(kind) => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.piano_controller_lane = crate::message::PianoControllerLane::Nrpn;
                state.piano_nrpn_kind = kind;
                state.piano_sysex_panel_open = false;
            }
            Message::PianoKeyPressed(note, velocity) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_keyboard_dragging = true;
                return self.set_drag_audition_note(Some((note, velocity)));
            }
            Message::PianoKeyHover(next) => {
                if self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .piano_keyboard_dragging
                {
                    return self.set_drag_audition_note(next);
                }
            }
            Message::PianoKeyReleased(_) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .piano_keyboard_dragging = false;
                return self.set_drag_audition_note(None);
            }
            Message::PianoNoteClick {
                note_index,
                position,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let shift = state.shift;

                if shift {
                    if state.piano_selected_notes.contains(&note_index) {
                        state.piano_selected_notes.remove(&note_index);
                    } else {
                        state.piano_selected_notes.insert(note_index);
                    }
                } else {
                    if !state.piano_selected_notes.contains(&note_index) {
                        state.piano_selected_notes.clear();
                        state.piano_selected_notes.insert(note_index);
                    }
                }

                if !state.piano_selected_notes.is_empty()
                    && let Some(piano) = state.piano.as_ref()
                {
                    let selected_indices: Vec<usize> =
                        state.piano_selected_notes.iter().copied().collect();
                    let original_notes: Vec<crate::state::PianoNote> = selected_indices
                        .iter()
                        .filter_map(|&idx| piano.notes.get(idx).cloned())
                        .collect();

                    state.piano_dragging_notes = Some(crate::state::DraggingNotes {
                        note_indices: selected_indices,
                        start_point: position,
                        current_point: position,
                        original_notes,
                    });
                }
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
            Message::PianoNotesDrag {
                position,
                note_index,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some(ref mut dragging) = state.piano_dragging_notes {
                    dragging.current_point = position;
                }
                state.piano_drag_hovered_note = note_index;
                let audition = note_index.and_then(|index| {
                    state
                        .piano
                        .as_ref()
                        .and_then(|piano| piano.notes.get(index))
                        .map(|note| (note.pitch, note.velocity))
                });
                drop(state);
                return self.set_drag_audition_note(audition);
            }
            Message::PianoNotesEndDrag => {
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    state.piano_drag_hovered_note = None;
                    state.piano_drag_highlight_active = false;
                }
                let stop_audition = self.set_drag_audition_note(None);
                let edit_task = (|| {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let copy = state.copy_modifier();
                    if let Some(dragging) = state.piano_dragging_notes.take() {
                        let zoom_x = state.piano_zoom_x;
                        let zoom_y = state.piano_zoom_y;
                        let tempo = state.tempo.max(1.0);
                        let tsig_num = state.time_signature_num.max(1) as f32;
                        let tsig_denom = state.time_signature_denom.max(1) as f32;
                        let row_h = ((14.0 * 7.0 / 12.0) * zoom_y).max(1.0);
                        let tracks_width = match state.tracks_width {
                            Length::Fixed(v) => v,
                            _ => 200.0,
                        };
                        let editor_width = (self.size.width - tracks_width - 3.0).max(1.0);
                        let samples_per_beat = (self.transport.playback_rate_hz as f32 * 60.0
                            / tempo)
                            * (4.0 / tsig_denom);
                        let samples_per_bar = samples_per_beat * tsig_num;
                        let total_samples = (samples_per_bar * self.ui.zoom_visible_bars).max(1.0);
                        let pps = ((editor_width / total_samples) * zoom_x).max(1.0e-6);

                        let delta_x = dragging.current_point.x - dragging.start_point.x;
                        let delta_y = dragging.current_point.y - dragging.start_point.y;

                        let delta_samples = (delta_x / pps) as i64;
                        let pitch_rows = state.piano_pitch_rows();
                        let delta_rows = (delta_y / row_h).round();

                        if !copy && delta_samples == 0 && delta_rows == 0.0 {
                            return Task::none();
                        }

                        let snap_sample = |sample: f32| -> usize {
                            if matches!(
                                self.timing.midi_snap_mode,
                                crate::message::SnapMode::NoSnap | crate::message::SnapMode::Clips
                            ) {
                                return sample.max(0.0) as usize;
                            }
                            self.timing
                                .midi_snap_mode
                                .snap_sample_drag(
                                    sample,
                                    delta_samples as f32,
                                    samples_per_beat,
                                    samples_per_bar,
                                )
                                .max(0.0) as usize
                        };

                        if copy && let Some(piano) = state.piano.as_ref() {
                            let track_name = piano.track_idx.clone();
                            let clip_idx = piano.clip_index;
                            let insert_base = piano.notes.len();

                            let notes: Vec<(usize, maolan_engine::message::MidiNoteData)> =
                                dragging
                                    .original_notes
                                    .iter()
                                    .enumerate()
                                    .map(|(offset, note)| {
                                        let new_start = snap_sample(
                                            note.start_sample as f32 + delta_samples as f32,
                                        );
                                        let new_pitch = pitch_rows.shift(note.pitch, delta_rows);
                                        (
                                            insert_base + offset,
                                            maolan_engine::message::MidiNoteData {
                                                start_sample: new_start,
                                                length_samples: note.length_samples,
                                                pitch: new_pitch,
                                                velocity: note.velocity,
                                                channel: note.channel,
                                                mpe: mpe_widgets_to_engine(&note.mpe),
                                            },
                                        )
                                    })
                                    .collect();

                            state.piano_selected_notes.clear();
                            drop(state);
                            return self.send(Action::InsertMidiNotes {
                                track_name,
                                clip_index: clip_idx,
                                notes,
                            });
                        }

                        if let Some(piano) = state.piano.as_mut() {
                            let track_name = piano.track_idx.clone();
                            let clip_idx = piano.clip_index;

                            let mut changed = false;
                            for &note_idx in &dragging.note_indices {
                                if let Some(note) = piano.notes.get_mut(note_idx) {
                                    let new_start = snap_sample(
                                        note.start_sample as f32 + delta_samples as f32,
                                    );
                                    let new_pitch = pitch_rows.shift(note.pitch, delta_rows);
                                    changed |=
                                        (new_start, new_pitch) != (note.start_sample, note.pitch);
                                    note.start_sample = new_start;
                                    note.pitch = new_pitch;
                                }
                            }

                            if !changed {
                                return Task::none();
                            }

                            let new_notes: Vec<maolan_engine::message::MidiNoteData> = dragging
                                .note_indices
                                .iter()
                                .filter_map(|&idx| piano.notes.get(idx))
                                .map(piano_note_to_engine)
                                .collect();
                            let old_notes: Vec<maolan_engine::message::MidiNoteData> = dragging
                                .original_notes
                                .iter()
                                .map(piano_note_to_engine)
                                .collect();

                            drop(state);
                            return self.send(Action::ModifyMidiNotes {
                                track_name,
                                clip_index: clip_idx,
                                note_indices: dragging.note_indices,
                                new_notes,
                                old_notes,
                            });
                        }
                    }
                    Task::none()
                })();
                return Task::batch(vec![stop_audition, edit_task]);
            }
            _ => {}
        }
        self.update_children(&message);
        Task::none()
    }
}
