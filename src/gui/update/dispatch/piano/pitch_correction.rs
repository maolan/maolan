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
                | Message::PitchCorrectionLayerSelected(..)
                | Message::PitchCorrectionVibratoDepthChanged(..)
                | Message::PitchCorrectionCopyHarmony
                | Message::PitchCorrectionDrawNote { .. }
                | Message::PitchCorrectionLayerMuteChanged { .. }
                | Message::PitchCorrectionLayerSoloChanged { .. }
                | Message::SelectAll
                | Message::PitchCorrectionFrameLikenessChanged(..)
                | Message::PitchCorrectionInertiaChanged(..)
                | Message::PitchCorrectionFormantCompensationChanged(..)
                | Message::PitchCorrectionContentKindChanged(..)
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
            Message::PitchCorrectionLayerSelected(ref layer_id) => {
                let mut state = self.state.write().expect("state lock poisoned");
                let all_layers = state
                    .pitch_correction
                    .as_ref()
                    .and_then(|pitch| {
                        state
                            .tracks
                            .iter()
                            .find(|track| track.name == pitch.track_idx)
                            .and_then(|track| track.audio.clips.get(pitch.clip_index))
                    })
                    .map(|clip| {
                        clip.layers
                            .iter()
                            .map(|layer| layer.id.clone())
                            .collect::<std::collections::HashSet<_>>()
                    })
                    .unwrap_or_default();
                let mut active = state
                    .pitch_correction_active_layers
                    .take()
                    .unwrap_or(all_layers);
                if active.contains(layer_id) {
                    active.remove(layer_id);
                } else {
                    active.insert(layer_id.clone());
                }
                state.pitch_correction_active_layers = Some(active);
                state.pitch_correction_primary_layer = Some(layer_id.clone());
                state.pitch_correction_selected_points.clear();
                state.pitch_correction_dragging_points = None;
            }
            Message::PitchCorrectionCopyHarmony => {
                let (mut clip, source_index, selected, track_idx, clip_index) = {
                    let state = self.state.read().expect("state lock poisoned");
                    let Some(pitch) = state.pitch_correction.as_ref() else {
                        return Task::none();
                    };
                    let Some(clip) = state
                        .tracks
                        .iter()
                        .find(|track| track.name == pitch.track_idx)
                        .and_then(|track| track.audio.clips.get(pitch.clip_index))
                        .cloned()
                    else {
                        return Task::none();
                    };
                    let source_index = state
                        .pitch_correction_primary_layer
                        .as_ref()
                        .and_then(|primary| {
                            clip.layers.iter().position(|layer| &layer.id == primary)
                        })
                        .or_else(|| {
                            clip.layers.iter().position(|layer| {
                                matches!(
                                    layer.kind,
                                    maolan_engine::message::AudioClipLayerKind::Separated
                                )
                            })
                        });
                    let Some(source_index) = source_index else {
                        return Task::none();
                    };
                    (
                        clip,
                        source_index,
                        state.pitch_correction_selected_points.clone(),
                        pitch.track_idx.clone(),
                        pitch.clip_index,
                    )
                };
                let source = clip.layers[source_index].clone();
                let source_id = source.id.clone();
                let selected = selected.into_iter().collect::<Vec<_>>();
                let harmony_count = clip
                    .layers
                    .iter()
                    .filter(|layer| {
                        matches!(
                            &layer.kind,
                            maolan_engine::message::AudioClipLayerKind::Harmony {
                                source_layer_id,
                            } if source_layer_id == &source_id
                        )
                    })
                    .count();
                let new_id = format!("{source_id}-harmony-{}", harmony_count + 1);
                let selected_points = selected
                    .iter()
                    .filter_map(|index| {
                        self.state
                            .read()
                            .expect("state lock poisoned")
                            .pitch_correction
                            .as_ref()
                            .and_then(|pitch| pitch.points.get(*index))
                            .cloned()
                    })
                    .filter(|point| point.layer_id.as_deref() == Some(source_id.as_str()))
                    .map(|point| crate::state::PitchCorrectionPoint {
                        layer_id: Some(new_id.clone()),
                        ..point
                    })
                    .collect::<Vec<_>>();
                if selected_points.is_empty() {
                    self.state.write().expect("state lock poisoned").message =
                        "Select a note to copy for harmony".to_string();
                    return Task::none();
                }
                let harmony = Self::harmony_layer_from_source(
                    &source,
                    new_id.clone(),
                    format!("{} Harmony {}", source.name, harmony_count + 1),
                    selected_points,
                    selected,
                );
                clip.layers.push(harmony);
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    if let Some(active) = state.pitch_correction_active_layers.as_mut() {
                        active.insert(new_id.clone());
                    }
                    state.pitch_correction_primary_layer = Some(new_id);
                    state.message = format!("Created harmony from '{}'", source.name);
                }
                return self.replace_layered_clip(track_idx, clip_index, clip);
            }
            Message::PitchCorrectionDrawNote { position } => {
                let (mut clip, source_index, track_idx, clip_index) = {
                    let state = self.state.read().expect("state lock poisoned");
                    let Some(pitch) = state.pitch_correction.as_ref() else {
                        return Task::none();
                    };
                    let Some(clip) = state
                        .tracks
                        .iter()
                        .find(|track| track.name == pitch.track_idx)
                        .and_then(|track| track.audio.clips.get(pitch.clip_index))
                        .cloned()
                    else {
                        return Task::none();
                    };
                    if clip.content_kind == maolan_engine::message::PitchContentKind::Vocal {
                        drop(state);
                        self.state.write().expect("state lock poisoned").message =
                            "New vocal notes must be copied from an existing sung note".to_string();
                        return Task::none();
                    }
                    let source_index = state
                        .pitch_correction_primary_layer
                        .as_ref()
                        .and_then(|primary| {
                            clip.layers.iter().position(|layer| &layer.id == primary)
                        })
                        .or_else(|| {
                            clip.layers.iter().position(|layer| {
                                matches!(
                                    layer.kind,
                                    maolan_engine::message::AudioClipLayerKind::Separated
                                )
                            })
                        });
                    let Some(source_index) = source_index else {
                        return Task::none();
                    };
                    (
                        clip,
                        source_index,
                        pitch.track_idx.clone(),
                        pitch.clip_index,
                    )
                };
                let source = clip.layers[source_index].clone();
                let source_id = source.id.clone();
                let Some((donor_index, donor)) = source
                    .clip
                    .pitch_correction_points
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, point)| point.start_sample)
                else {
                    self.state.write().expect("state lock poisoned").message =
                        "An instrument donor note is required".to_string();
                    return Task::none();
                };
                let row_h = ((14.0 * 7.0 / 12.0)
                    * self.state.read().expect("state lock poisoned").piano_zoom_y)
                    .max(1.0);
                let pps = self.pixels_per_sample()
                    * self
                        .state
                        .read()
                        .expect("state lock poisoned")
                        .piano_zoom_x
                        .max(1.0);
                let start_sample = ((position.x / pps).max(0.0) as usize)
                    .min(source.clip.length.saturating_sub(1));
                let target_pitch = (f32::from(PITCH_MAX) - position.y / row_h)
                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999);
                let harmony_count = clip
                    .layers
                    .iter()
                    .filter(|layer| {
                        matches!(
                            &layer.kind,
                            maolan_engine::message::AudioClipLayerKind::Harmony {
                                source_layer_id,
                            } if source_layer_id == &source_id
                        )
                    })
                    .count();
                let new_id = format!("{source_id}-harmony-{}", harmony_count + 1);
                let point = crate::state::PitchCorrectionPoint {
                    layer_id: Some(new_id.clone()),
                    note_id: None,
                    start_sample,
                    length_samples: donor.length_samples,
                    detected_midi_pitch: target_pitch,
                    target_midi_pitch: target_pitch,
                    clarity: 1.0,
                };
                let harmony = Self::harmony_layer_from_source(
                    &source,
                    new_id.clone(),
                    format!("{} Harmony {}", source.name, harmony_count + 1),
                    vec![point],
                    vec![donor_index],
                );
                clip.layers.push(harmony);
                {
                    let mut state = self.state.write().expect("state lock poisoned");
                    if let Some(active) = state.pitch_correction_active_layers.as_mut() {
                        active.insert(new_id.clone());
                    }
                    state.pitch_correction_primary_layer = Some(new_id);
                    state.message = format!("Created note from '{}'", source.name);
                }
                return self.replace_layered_clip(track_idx, clip_index, clip);
            }
            Message::PitchCorrectionLayerMuteChanged { layer_id, muted } => {
                let (mut clip, track_idx, clip_index) = {
                    let state = self.state.read().expect("state lock poisoned");
                    let Some(pitch) = state.pitch_correction.as_ref() else {
                        return Task::none();
                    };
                    let Some(clip) = state
                        .tracks
                        .iter()
                        .find(|track| track.name == pitch.track_idx)
                        .and_then(|track| track.audio.clips.get(pitch.clip_index))
                        .cloned()
                    else {
                        return Task::none();
                    };
                    (clip, pitch.track_idx.clone(), pitch.clip_index)
                };
                let Some(layer) = clip.layers.iter_mut().find(|layer| layer.id == layer_id) else {
                    return Task::none();
                };
                layer.muted = muted;
                return self.replace_layered_clip(track_idx, clip_index, clip);
            }
            Message::PitchCorrectionLayerSoloChanged { layer_id, solo } => {
                let (mut clip, track_idx, clip_index) = {
                    let state = self.state.read().expect("state lock poisoned");
                    let Some(pitch) = state.pitch_correction.as_ref() else {
                        return Task::none();
                    };
                    let Some(clip) = state
                        .tracks
                        .iter()
                        .find(|track| track.name == pitch.track_idx)
                        .and_then(|track| track.audio.clips.get(pitch.clip_index))
                        .cloned()
                    else {
                        return Task::none();
                    };
                    (clip, pitch.track_idx.clone(), pitch.clip_index)
                };
                let Some(layer) = clip.layers.iter_mut().find(|layer| layer.id == layer_id) else {
                    return Task::none();
                };
                layer.solo = solo;
                return self.replace_layered_clip(track_idx, clip_index, clip);
            }
            Message::PitchCorrectionVibratoDepthChanged(value) => {
                self.state
                    .write()
                    .expect("state lock poisoned")
                    .pitch_correction_vibrato_depth = value.clamp(0.0, 1.0);
                return self.sync_pitch_correction_realtime();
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
                            if point.layer_id.as_ref().is_some_and(|layer_id| {
                                state
                                    .pitch_correction_active_layers
                                    .as_ref()
                                    .is_some_and(|active| !active.contains(layer_id))
                            }) {
                                return None;
                            }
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
                            pitch_correction
                                .points
                                .iter()
                                .enumerate()
                                .filter_map(|(index, point)| {
                                    point.layer_id.as_ref().map_or(Some(index), |layer_id| {
                                        state
                                            .pitch_correction_active_layers
                                            .as_ref()
                                            .is_none_or(|active| active.contains(layer_id))
                                            .then_some(index)
                                    })
                                })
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
            Message::PitchCorrectionContentKindChanged(content_kind) => {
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
                let current_detector = {
                    let mut state = self.state.write().expect("state lock poisoned");
                    let Some(track) = state.tracks.iter_mut().find(|t| t.name == track_idx) else {
                        return Task::none();
                    };
                    let changed = track.pitch_content_kind != content_kind
                        || track
                            .audio
                            .clips
                            .iter()
                            .any(|clip| clip.content_kind != content_kind);
                    if !changed {
                        return Task::none();
                    }
                    track.pitch_content_kind = content_kind;
                    for clip in &mut track.audio.clips {
                        clip.content_kind = content_kind;
                    }
                    track
                        .audio
                        .clips
                        .get(clip_idx)
                        .map(|clip| clip.pitch_correction_detector)
                };
                let Some(current_detector) = current_detector else {
                    return Task::none();
                };
                let content_task = self.send(Action::TrackSetContentKind {
                    track_name: track_idx,
                    content_kind,
                });
                if matches!(
                    current_detector,
                    maolan_engine::message::PitchCorrectionDetector::Neural
                        | maolan_engine::message::PitchCorrectionDetector::BasicPitch
                ) {
                    let detector_task = self.update(Message::PitchCorrectionDetectorChanged(
                        maolan_engine::message::PitchCorrectionDetector::Neural,
                    ));
                    return Task::batch([content_task, detector_task]);
                }
                return content_task;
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
                    let current_detector = if clip.layers.is_empty() {
                        clip.pitch_correction_detector
                    } else {
                        maolan_engine::message::PitchCorrectionDetector::Vespa
                    };
                    let detector = if detector
                        == maolan_engine::message::PitchCorrectionDetector::Neural
                        && clip.content_kind == maolan_engine::message::PitchContentKind::Instrument
                    {
                        maolan_engine::message::PitchCorrectionDetector::BasicPitch
                    } else {
                        detector
                    };
                    if current_detector == detector {
                        drop(state);
                        return self.open_clip_pitch_correction(track_idx, clip_idx);
                    }
                    let removed_layers = !clip.layers.is_empty();
                    if removed_layers {
                        clip.layers.clear();
                        clip.layer_manifest = None;
                    }
                    clip.pitch_correction_detector = detector;
                    clip.pitch_correction_points.clear();
                    clip.pitch_correction_preview_name = None;
                    if removed_layers {
                        state.pitch_correction_active_layers = None;
                        state.pitch_correction_primary_layer = None;
                    }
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
                    if clip.pitch_correction_mode == mode {
                        return Task::none();
                    }
                    clip.pitch_correction_mode = mode;
                    if mode == maolan_engine::message::PitchCorrectionMode::Shift {
                        // Back to live shifting: drop resynthesis previews so
                        // the engine applies the points in realtime.
                        clip.pitch_correction_preview_name = None;
                        for layer in &mut clip.layers {
                            layer.clip.pitch_correction_preview_name = None;
                        }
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
                    Ok(previews) => {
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
                            for (layer_id, preview_name, _) in previews {
                                if let Some(layer_id) = layer_id {
                                    if let Some(layer) =
                                        clip.layers.iter_mut().find(|layer| layer.id == layer_id)
                                    {
                                        layer.clip.pitch_correction_preview_name =
                                            Some(preview_name);
                                    }
                                } else {
                                    clip.pitch_correction_preview_name = Some(preview_name);
                                }
                            }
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
