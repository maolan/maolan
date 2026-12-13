use super::*;

impl Maolan {
    pub(super) fn handle_pitch_correction(&mut self, message: Message) -> PianoDispatch {
        if !matches!(
            message,
            Message::PitchCorrectionPointClick { .. }
                | Message::PitchCorrectionSnapToNearest { .. }
                | Message::PitchCorrectionPointsDrag { .. }
                | Message::PitchCorrectionPointsEndDrag
                | Message::PitchCorrectionSelectRectStart { .. }
                | Message::PitchCorrectionSelectRectDrag { .. }
                | Message::PitchCorrectionSelectRectEnd
                | Message::PitchCorrectionClearSelection
                | Message::SelectAll
                | Message::PitchCorrectionFrameLikenessChanged(..)
                | Message::PitchCorrectionInertiaChanged(..)
                | Message::PitchCorrectionFormantCompensationChanged(..)
                | Message::PitchCorrectionDetectorChanged(..)
                | Message::PitchCorrectionModeChanged(..)
                | Message::ClipPitchCorrectionResynthFinished { .. }
        ) {
            return PianoDispatch::Unhandled(Box::new(message));
        }
        PianoDispatch::Task(self.handle_pitch_correction_matched(message))
    }

    fn handle_pitch_correction_matched(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::PitchCorrectionPointClick {
                point_index,
                position,
            } => {
                let mut state = self.state.write().expect("state lock poisoned");
                let shift = state.shift;

                if shift {
                    if state
                        .pitch_correction_selected_points
                        .contains(&point_index)
                    {
                        state.pitch_correction_selected_points.remove(&point_index);
                    } else {
                        state.pitch_correction_selected_points.insert(point_index);
                    }
                } else if !state
                    .pitch_correction_selected_points
                    .contains(&point_index)
                {
                    state.pitch_correction_selected_points.clear();
                    state.pitch_correction_selected_points.insert(point_index);
                }

                if !state.pitch_correction_selected_points.is_empty()
                    && let Some(pitch_correction) = state.pitch_correction.as_ref()
                {
                    let point_indices: Vec<usize> = state
                        .pitch_correction_selected_points
                        .iter()
                        .copied()
                        .collect();
                    let original_points = point_indices
                        .iter()
                        .filter_map(|&idx| pitch_correction.points.get(idx).cloned())
                        .collect();
                    state.pitch_correction_dragging_points =
                        Some(crate::state::DraggingPitchCorrectionPoints {
                            point_indices,
                            start_point: position,
                            current_point: position,
                            original_points,
                        });
                }
            }
            Message::PitchCorrectionSnapToNearest { point_index } => {
                return self.snap_pitch_correction_points_to_nearest(point_index);
            }
            Message::PitchCorrectionPointsDrag { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some(ref mut dragging) = state.pitch_correction_dragging_points {
                    dragging.current_point = position;
                }
            }
            Message::PitchCorrectionPointsEndDrag => {
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some(dragging) = state.pitch_correction_dragging_points.take() {
                    let zoom_y = state.piano_zoom_y;
                    let row_h = ((14.0 * 7.0 / 12.0) * zoom_y).max(1.0);
                    let delta_y = dragging.current_point.y - dragging.start_point.y;
                    let delta_pitch = -(delta_y / row_h);
                    if delta_pitch.abs() <= f32::EPSILON {
                        return Task::none();
                    }
                    if let Some(pitch_correction) = state.pitch_correction.as_mut() {
                        for (point_idx, original_point) in dragging
                            .point_indices
                            .iter()
                            .copied()
                            .zip(dragging.original_points.iter())
                        {
                            if let Some(point) = pitch_correction.points.get_mut(point_idx) {
                                point.target_midi_pitch = (original_point.target_midi_pitch
                                    + delta_pitch)
                                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999);
                            }
                        }
                        state.message = format!(
                            "Adjusted {} pitch segment{}",
                            dragging.point_indices.len(),
                            if dragging.point_indices.len() == 1 {
                                ""
                            } else {
                                "s"
                            }
                        );
                        drop(state);
                        return self.sync_pitch_correction_realtime();
                    }
                }
            }
            Message::PitchCorrectionSelectRectStart { position } => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.pitch_correction_dragging_points = None;
                state.pitch_correction_selecting_rect = Some((position, position));
            }
            Message::PitchCorrectionSelectRectDrag { position } => {
                let base_pps = self.pixels_per_sample();
                let mut state = self.state.write().expect("state lock poisoned");
                if let Some((start, _)) = state.pitch_correction_selecting_rect {
                    state.pitch_correction_selecting_rect = Some((start, position));
                    let shift = state.shift;
                    let Some(pitch_correction) = state.pitch_correction.as_ref() else {
                        return Task::none();
                    };
                    let left = start.x.min(position.x);
                    let right = start.x.max(position.x);
                    let top = start.y.min(position.y);
                    let bottom = start.y.max(position.y);
                    let zoom_y = state.piano_zoom_y;
                    let row_h = ((14.0 * 7.0 / 12.0) * zoom_y).max(1.0);
                    let pps = base_pps * state.piano_zoom_x.max(1.0);
                    let selected = pitch_correction
                        .points
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, point)| {
                            let x = point.start_sample as f32 * pps;
                            let width = (point.length_samples as f32 * pps).max(6.0);
                            let y = (f32::from(PITCH_MAX)
                                - point.target_midi_pitch.clamp(0.0, f32::from(PITCH_MAX))
                                + 0.5)
                                * row_h;
                            let height =
                                (row_h * (0.45 + 0.35 * point.clarity.clamp(0.0, 1.0))).max(6.0);
                            let rect_left = x;
                            let rect_right = x + width;
                            let rect_top = y - height * 0.5;
                            let rect_bottom = rect_top + height;
                            (rect_left < right
                                && rect_right > left
                                && rect_top < bottom
                                && rect_bottom > top)
                                .then_some(idx)
                        })
                        .collect::<std::collections::HashSet<_>>();
                    if shift {
                        state
                            .pitch_correction_selected_points
                            .extend(selected.iter().copied());
                    } else {
                        state.pitch_correction_selected_points = selected;
                    }
                }
            }
            Message::PitchCorrectionSelectRectEnd => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.pitch_correction_selecting_rect = None;
            }
            Message::PitchCorrectionClearSelection => {
                let mut state = self.state.write().expect("state lock poisoned");
                state.pitch_correction_selected_points.clear();
                state.pitch_correction_dragging_points = None;
                state.pitch_correction_selecting_rect = None;
            }
            Message::SelectAll => {
                let view = self.state.read().expect("state lock poisoned").view.clone();
                if matches!(view, crate::state::View::Piano) {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let all_notes = state
                        .piano
                        .as_ref()
                        .map(|piano| {
                            let drum_grid = state
                                .tracks
                                .iter()
                                .find(|t| t.name == piano.track_idx)
                                .is_some_and(|t| {
                                    matches!(
                                        t.midi.editor_view_mode,
                                        crate::message::MidiEditorViewMode::DrumGrid
                                    )
                                });
                            let rows = state.piano_pitch_rows();
                            piano
                                .notes
                                .iter()
                                .enumerate()
                                .filter(|(_, note)| drum_grid || rows.row(note.pitch).is_some())
                                .map(|(idx, _)| idx)
                                .collect::<std::collections::HashSet<_>>()
                        })
                        .unwrap_or_default();
                    state.piano_selected_notes = all_notes;
                    state.piano_selecting_rect = None;
                    state.piano_dragging_notes = None;
                    return Task::none();
                }
                if matches!(view, crate::state::View::PitchCorrection) {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let all_points = state
                        .pitch_correction
                        .as_ref()
                        .map(|pitch_correction| {
                            (0..pitch_correction.points.len())
                                .collect::<std::collections::HashSet<_>>()
                        })
                        .unwrap_or_default();
                    state.pitch_correction_selected_points = all_points;
                    state.pitch_correction_dragging_points = None;
                    state.pitch_correction_selecting_rect = None;
                    return Task::none();
                }
            }
            Message::PitchCorrectionFrameLikenessChanged(value) => {
                let clamped = value.clamp(0.05, 2.0);
                let mut state = self.state.write().expect("state lock poisoned");
                state.pitch_correction_frame_likeness = clamped;
                if let Some(pitch_correction) = state.pitch_correction.as_mut() {
                    Self::regroup_pitch_correction_frames(pitch_correction, clamped);
                    state.pitch_correction_selected_points.clear();
                    state.pitch_correction_dragging_points = None;
                    state.pitch_correction_selecting_rect = None;
                }
                drop(state);
                return self.sync_pitch_correction_realtime();
            }
            Message::PitchCorrectionInertiaChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .pitch_correction_inertia_ms = value.min(1000);
                return self.sync_pitch_correction_realtime();
            }
            Message::PitchCorrectionFormantCompensationChanged(enabled) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .pitch_correction_formant_compensation = enabled;
                return self.sync_pitch_correction_realtime();
            }
            Message::PitchCorrectionDetectorChanged(detector) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .pitch_correction_detector = detector;
                let target = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .pitch_correction
                        .as_ref()
                        .map(|pc| (pc.track_idx.clone(), pc.clip_index))
                };
                let Some((track_idx, clip_idx)) = target else {
                    return Task::none();
                };
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let Some(clip) = state
                        .tracks
                        .iter_mut()
                        .find(|t| t.name == track_idx)
                        .and_then(|t| t.audio.clips.get_mut(clip_idx))
                    else {
                        return Task::none();
                    };
                    clip.pitch_correction_detector = detector;
                    // Force re-analysis with the new detector and drop any
                    // preview rendered from the old detector's points.
                    clip.pitch_correction_points.clear();
                    clip.pitch_correction_preview_name = None;
                }
                return self.open_clip_pitch_correction(track_idx, clip_idx);
            }
            Message::PitchCorrectionModeChanged(mode) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .pitch_correction_mode = mode;
                let target = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .pitch_correction
                        .as_ref()
                        .map(|pc| (pc.track_idx.clone(), pc.clip_index))
                };
                let Some((track_idx, clip_idx)) = target else {
                    return Task::none();
                };
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let Some(clip) = state
                        .tracks
                        .iter_mut()
                        .find(|t| t.name == track_idx)
                        .and_then(|t| t.audio.clips.get_mut(clip_idx))
                    else {
                        return Task::none();
                    };
                    clip.pitch_correction_mode = mode;
                    if mode == maolan_engine::message::PitchCorrectionMode::Shift {
                        // Back to live shifting: drop the resynthesis preview
                        // so the engine applies the points in realtime.
                        clip.pitch_correction_preview_name = None;
                    }
                }
                // Resynth mode re-renders through sync_pitch_correction_realtime.
                return self.sync_pitch_correction_realtime();
            }
            Message::ClipPitchCorrectionResynthFinished {
                track_idx,
                clip_index,
                clip_name,
                clip_start,
                result,
            } => {
                self.generate.resynth_render_in_progress = false;
                let clip_state = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .tracks
                        .iter()
                        .find(|t| t.name == track_idx)
                        .and_then(|t| t.audio.clips.get(clip_index))
                        .map(|clip| (clip.name.clone(), clip.start))
                };
                let Some((current_name, current_start)) = clip_state else {
                    return Task::none();
                };
                if current_name != clip_name || current_start != clip_start {
                    return Task::none();
                }
                match result {
                    Ok((preview_name, _)) => {
                        self.state.write().expect("state lock poisoned").message =
                            format!("Resynthesized preview ready for '{clip_name}'");
                        if let Some(clip) = self
                            .state
                            .write()
                            .expect("state lock poisoned")
                            .tracks
                            .iter_mut()
                            .find(|t| t.name == track_idx)
                            .and_then(|t| t.audio.clips.get_mut(clip_index))
                        {
                            clip.pitch_correction_preview_name = Some(preview_name);
                        }
                        // Push the preview to the engine directly (sync would
                        // treat the fresh preview as stale and re-render).
                        if let Some(action) = self.current_pitch_correction_action() {
                            return self.send(action);
                        }
                        return Task::none();
                    }
                    Err(e) => {
                        self.state.write().expect("state lock poisoned").message =
                            format!("Resynthesis failed for '{clip_name}': {e}");
                        return Task::none();
                    }
                }
            }
            _ => {}
        }
        self.update_children(&message);
        Task::none()
    }
}
