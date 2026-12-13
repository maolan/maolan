use super::*;

impl Maolan {
    pub(in crate::gui) fn open_clip_pitch_correction(
        &mut self,
        track_idx: String,
        clip_idx: usize,
    ) -> Task<Message> {
        if self.transport.playing {
            self.state.write().expect("state lock poisoned").message =
                "Pitch correction is unavailable while playing or paused".to_string();
            return Task::none();
        }
        let Some(session_root) = self.session_dir.clone() else {
            self.state.write().expect("state lock poisoned").message =
                "Pitch correction requires an opened/saved session".to_string();
            return Task::none();
        };
        let clip = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|t| t.name == track_idx)
                .and_then(|t| t.audio.clips.get(clip_idx))
                .cloned()
        };
        let Some(clip) = clip else {
            self.state.write().expect("state lock poisoned").message =
                "Audio clip not found".to_string();
            return Task::none();
        };
        let request = {
            let state = self.state.read().expect("state lock poisoned");
            ClipPitchCorrectionRequest {
                track_idx: track_idx.clone(),
                clip_idx,
                clip_name: clip.name.clone(),
                start: clip.start,
                source_name: clip
                    .pitch_correction_source_name
                    .clone()
                    .unwrap_or_else(|| clip.name.clone()),
                source_offset: clip.pitch_correction_source_offset.unwrap_or(clip.offset),
                source_length: clip.pitch_correction_source_length.unwrap_or(clip.length),
                frame_likeness: clip
                    .pitch_correction_frame_likeness
                    .unwrap_or(state.pitch_correction_frame_likeness),
                detector: clip.pitch_correction_detector,
            }
        };
        if !clip.pitch_correction_points.is_empty() {
            self.state.write().expect("state lock poisoned").message =
                format!("Opened pitch correction for '{}'", request.clip_name);
            return Task::done(Message::ClipOpenPitchCorrectionFinished {
                request: request.clone(),
                result: Ok(crate::state::PitchCorrectionData {
                    track_idx: request.track_idx.clone(),
                    clip_index: request.clip_idx,
                    clip_name: request.clip_name.clone(),
                    clip_length_samples: request.source_length,
                    frame_likeness: request.frame_likeness,
                    raw_points: clip.pitch_correction_points.clone(),
                    points: clip.pitch_correction_points,
                }),
            });
        }
        let source_path = if std::path::Path::new(&request.source_name).is_absolute() {
            std::path::PathBuf::from(&request.source_name)
        } else {
            session_root.join(&request.source_name)
        };
        if !source_path.exists() {
            self.state.write().expect("state lock poisoned").message =
                format!("Audio clip source is missing: {}", source_path.display());
            return Task::none();
        }

        if let Ok(Some(pitch_correction)) =
            Self::load_cached_pitch_correction(&session_root, &source_path, &request)
        {
            self.state.write().expect("state lock poisoned").message =
                format!("Opened cached pitch correction for '{}'", request.clip_name);
            return Task::done(Message::ClipOpenPitchCorrectionFinished {
                request,
                result: Ok(pitch_correction),
            });
        }

        self.state.write().expect("state lock poisoned").message =
            format!("Opening pitch correction for '{}'...", request.clip_name);
        self.generate.clip_pitch_correction_in_progress = true;
        self.generate.clip_pitch_correction_progress = 0.0;
        self.generate.clip_pitch_correction_clip_name = request.clip_name.clone();
        self.generate.clip_pitch_correction_operation = Some("Starting".to_string());
        let session_root_for_cache = session_root.clone();
        Task::run(
            {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                tokio::spawn(async move {
                    let tx_clone = tx.clone();
                    let clip_name_for_progress = request.clip_name.clone();
                    let mut last_progress_bucket: Option<u16> = None;
                    let mut last_operation: Option<String> = None;
                    let progress_fn = move |progress: f32, operation: Option<String>| {
                        let clamped = progress.clamp(0.0, 1.0);
                        let bucket = (clamped * 100.0).round() as u16;
                        if last_progress_bucket == Some(bucket) && last_operation == operation {
                            return;
                        }
                        last_progress_bucket = Some(bucket);
                        last_operation = operation.clone();
                        if tx_clone
                            .send(Message::ClipOpenPitchCorrectionProgress {
                                clip_name: clip_name_for_progress.clone(),
                                progress: clamped,
                                operation,
                            })
                            .is_err()
                        {}
                    };

                    let result = Self::analyze_audio_clip_pitch_correction(
                        &source_path,
                        &request.clip_name,
                        request.source_offset,
                        request.source_length,
                        request.frame_likeness,
                        request.detector,
                        progress_fn,
                    )
                    .await
                    .map_err(|e| e.to_string());
                    if let Ok(ref pitch_correction) = result
                        && let Err(_err) = Self::save_cached_pitch_correction(
                            &session_root_for_cache,
                            &source_path,
                            &request,
                            pitch_correction,
                        )
                    {}
                    if tx
                        .send(Message::ClipOpenPitchCorrectionFinished { request, result })
                        .is_err()
                    {
                        return;
                    }
                    drop(tx);
                });

                maolan_widgets::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
            |msg| msg,
        )
    }

    pub(in crate::gui) fn start_clip_stretch_requests(
        &mut self,
        requests: Vec<ClipStretchRequest>,
    ) -> Task<Message> {
        let Some(session_root) = self.session_dir.clone() else {
            self.state.write().expect("state lock poisoned").message =
                "Stretching audio clips requires an opened/saved session".to_string();
            return Task::none();
        };
        if requests.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                let stretches = requests.into_iter().map(|request| {
                    let session_root = session_root.clone();
                    async move {
                        let source_path = if std::path::Path::new(&request.clip_name).is_absolute()
                        {
                            std::path::PathBuf::from(&request.clip_name)
                        } else {
                            session_root.join(&request.clip_name)
                        };
                        let result = if source_path.exists() {
                            Self::stretch_audio_clip_with_timestretch(
                                &source_path,
                                &session_root,
                                &request.clip_name,
                                request.offset,
                                request.length,
                                request.stretch_ratio,
                            )
                            .await
                            .map_err(|e| e.to_string())
                        } else {
                            Err(format!(
                                "Audio clip source is missing: {}",
                                source_path.display()
                            ))
                        };
                        (request, result)
                    }
                });
                maolan_widgets::iced::futures::future::join_all(stretches).await
            },
            |results| Message::ClipStretchFinished { results },
        )
    }

    pub(in crate::gui) fn write_pitch_correction_midi_file(
        path: &std::path::Path,
        sample_rate: u32,
        points: &[crate::state::PitchCorrectionPoint],
    ) -> Result<usize, String> {
        let ppq = 480_u16;
        let ticks_per_second = 960_u64;
        let sample_rate = sample_rate.max(1) as u64;
        let mut midi_events = Vec::new();

        for point in points {
            if point.length_samples == 0 || !point.target_midi_pitch.is_finite() {
                continue;
            }
            let key = point.target_midi_pitch.round().clamp(0.0, 127.0) as u8;
            let velocity = (point.clarity.clamp(0.0, 1.0) * 126.0).round() as u8 + 1;
            midi_events.push((point.start_sample as u64, false, key, velocity));
            midi_events.push((
                point.start_sample.saturating_add(point.length_samples) as u64,
                true,
                key,
                0,
            ));
        }

        midi_events.sort_by_key(|(sample, note_off, key, _)| (*sample, !*note_off, *key));

        let mut track_events = vec![midly::TrackEvent {
            delta: midly::num::u28::new(0),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(midly::num::u24::new(
                500_000,
            ))),
        }];
        let mut prev_ticks = 0_u64;
        let mut note_count = 0usize;
        for (sample, note_off, key, velocity) in midi_events {
            let ticks = sample.saturating_mul(ticks_per_second) / sample_rate;
            let delta = ticks.saturating_sub(prev_ticks).min(u32::MAX as u64) as u32;
            prev_ticks = ticks;
            let message = if note_off {
                midly::MidiMessage::NoteOff {
                    key: midly::num::u7::new(key),
                    vel: midly::num::u7::new(0),
                }
            } else {
                note_count += 1;
                midly::MidiMessage::NoteOn {
                    key: midly::num::u7::new(key),
                    vel: midly::num::u7::new(velocity),
                }
            };
            track_events.push(midly::TrackEvent {
                delta: midly::num::u28::new(delta),
                kind: midly::TrackEventKind::Midi {
                    channel: midly::num::u4::new(0),
                    message,
                },
            });
        }
        track_events.push(midly::TrackEvent {
            delta: midly::num::u28::new(0),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
        });

        let smf = midly::Smf {
            header: midly::Header::new(
                midly::Format::SingleTrack,
                midly::Timing::Metrical(midly::num::u15::new(ppq)),
            ),
            tracks: vec![track_events],
        };
        let mut file = fs::File::create(path).map_err(|e| e.to_string())?;
        smf.write_std(&mut file).map_err(|e| e.to_string())?;
        Ok(note_count)
    }

    pub(in crate::gui) fn current_pitch_correction_action(&self) -> Option<Action> {
        let (
            preview_name,
            track_name,
            clip_index,
            source_name,
            source_offset,
            source_length,
            points,
            frame_likeness,
            inertia_ms,
            formant_compensation,
        ) = ({
            let state = self.state.read().expect("state lock poisoned");
            let pitch_correction = state.pitch_correction.as_ref()?;
            state
                .tracks
                .iter()
                .find(|t| t.name == pitch_correction.track_idx)
                .and_then(|t| t.audio.clips.get(pitch_correction.clip_index))
                .cloned()
                .map(|clip| {
                    (
                        clip.pitch_correction_preview_name.clone(),
                        pitch_correction.track_idx.clone(),
                        pitch_correction.clip_index,
                        clip.pitch_correction_source_name
                            .clone()
                            .unwrap_or_else(|| clip.name.clone()),
                        clip.pitch_correction_source_offset.unwrap_or(clip.offset),
                        clip.pitch_correction_source_length.unwrap_or(clip.length),
                        pitch_correction.points.clone(),
                        pitch_correction.frame_likeness,
                        state.pitch_correction_inertia_ms.min(1000),
                        state.pitch_correction_formant_compensation,
                    )
                })
        })?;

        Some(Action::SetClipPitchCorrection {
            track_name,
            clip_index,
            preview_name,
            source_name: Some(source_name),
            source_offset: Some(source_offset),
            source_length: Some(source_length),
            pitch_correction_points: points
                .into_iter()
                .map(|point| maolan_engine::message::PitchCorrectionPointData {
                    start_sample: point.start_sample,
                    length_samples: point.length_samples,
                    detected_midi_pitch: point.detected_midi_pitch,
                    target_midi_pitch: point.target_midi_pitch,
                    clarity: point.clarity,
                })
                .collect(),
            pitch_correction_frame_likeness: Some(frame_likeness),
            pitch_correction_inertia_ms: Some(inertia_ms),
            pitch_correction_formant_compensation: Some(formant_compensation),
        })
    }

    pub(in crate::gui) fn sync_pitch_correction_realtime(&mut self) -> Task<Message> {
        let Some(action) = self.current_pitch_correction_action() else {
            self.state.write().expect("state lock poisoned").message =
                "Audio clip not found".to_string();
            return Task::none();
        };
        // In resynthesis mode any edit invalidates the rendered preview:
        // clear it so playback does not use stale audio, and schedule a
        // re-render unless one is already running.
        let mut render_track: Option<(String, usize)> = None;
        {
            let mut state = self.state.write().expect("state lock poisoned");
            let target = state
                .pitch_correction
                .as_ref()
                .map(|pc| (pc.track_idx.clone(), pc.clip_index));
            if let Some((track_idx, clip_index)) = target
                && let Some(clip) = state
                    .tracks
                    .iter_mut()
                    .find(|t| t.name == track_idx)
                    .and_then(|t| t.audio.clips.get_mut(clip_index))
            {
                clip.pitch_correction_preview_name = None;
                if clip.pitch_correction_mode
                    == maolan_engine::message::PitchCorrectionMode::Resynth
                    && !clip.pitch_correction_points.is_empty()
                    && !self.generate.resynth_render_in_progress
                {
                    render_track = Some((track_idx, clip_index));
                }
            }
        }
        let render_task = match render_track {
            Some((track_idx, clip_index)) => {
                self.start_resynth_preview_render(track_idx, clip_index)
            }
            None => Task::none(),
        };
        Task::batch([self.send(action), render_task])
    }

    pub(in crate::gui) fn start_resynth_preview_render(
        &mut self,
        track_idx: String,
        clip_index: usize,
    ) -> Task<Message> {
        let Some(session_root) = self.session_dir.clone() else {
            return Task::none();
        };
        let clip = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|t| t.name == track_idx)
                .and_then(|t| t.audio.clips.get(clip_index))
                .cloned()
        };
        let Some(clip) = clip else {
            return Task::none();
        };
        if clip.pitch_correction_points.is_empty() {
            return Task::none();
        }
        self.generate.resynth_render_in_progress = true;
        let source_name = clip
            .pitch_correction_source_name
            .clone()
            .unwrap_or_else(|| clip.name.clone());
        let source_path = if std::path::Path::new(&source_name).is_absolute() {
            std::path::PathBuf::from(&source_name)
        } else {
            session_root.join(&source_name)
        };
        let clip_name = clip.name.clone();
        let clip_start = clip.start;
        let offset = clip.pitch_correction_source_offset.unwrap_or(clip.offset);
        let length = clip.pitch_correction_source_length.unwrap_or(clip.length);
        let points = clip.pitch_correction_points.clone();
        Task::perform(
            async move {
                let result = Maolan::render_audio_clip_pitch_correction_with_vocoder(
                    &source_path,
                    &session_root,
                    &clip_name,
                    offset,
                    length,
                    &points,
                    |_, _| {},
                )
                .await
                .map(|(name, frames, _)| (name, frames))
                .map_err(|e| e.to_string());
                Message::ClipPitchCorrectionResynthFinished {
                    track_idx,
                    clip_index,
                    clip_name,
                    clip_start,
                    result,
                }
            },
            |msg| msg,
        )
    }

    pub(in crate::gui) fn snap_pitch_correction_points_to_nearest(
        &mut self,
        point_index: usize,
    ) -> Task<Message> {
        let mut state = self.state.write().expect("state lock poisoned");
        let selection = if state
            .pitch_correction_selected_points
            .contains(&point_index)
        {
            let mut indices: Vec<usize> = state
                .pitch_correction_selected_points
                .iter()
                .copied()
                .collect();
            indices.sort_unstable();
            indices
        } else {
            state.pitch_correction_selected_points.clear();
            state.pitch_correction_selected_points.insert(point_index);
            vec![point_index]
        };
        state.pitch_correction_dragging_points = None;
        state.pitch_correction_selecting_rect = None;

        let Some(pitch_correction) = state.pitch_correction.as_mut() else {
            return Task::none();
        };
        let mut snapped = 0usize;
        for idx in selection.iter().copied() {
            if let Some(point) = pitch_correction.points.get_mut(idx) {
                let snapped_pitch = point
                    .target_midi_pitch
                    .round()
                    .clamp(0.0, f32::from(PITCH_MAX));
                if (point.target_midi_pitch - snapped_pitch).abs() > f32::EPSILON {
                    point.target_midi_pitch = snapped_pitch;
                    snapped = snapped.saturating_add(1);
                }
            }
        }
        state.message = if snapped == 0 {
            if selection.len() == 1 {
                "Pitch segment is already on the nearest note".to_string()
            } else {
                "Selected pitch segments are already on the nearest notes".to_string()
            }
        } else if selection.len() == 1 {
            "Snapped pitch segment to nearest note".to_string()
        } else {
            format!("Snapped {} pitch segments to nearest notes", snapped)
        };
        drop(state);
        if snapped > 0 {
            return self.sync_pitch_correction_realtime();
        }
        Task::none()
    }
}
