use super::*;
use crate::message::ClipVespaSeparationRequest;

impl Maolan {
    pub(in crate::gui) fn layered_pitch_correction_data(
        clip: &crate::state::AudioClip,
        track_idx: String,
        clip_index: usize,
    ) -> crate::state::PitchCorrectionData {
        let mut points = Vec::new();
        for layer in &clip.layers {
            points.extend(layer.clip.pitch_correction_points.iter().map(|point| {
                crate::state::PitchCorrectionPoint {
                    layer_id: Some(layer.id.clone()),
                    ..point.clone()
                }
            }));
        }
        let mut data = crate::state::PitchCorrectionData {
            track_idx,
            clip_index,
            clip_name: clip.name.clone(),
            clip_length_samples: clip.length,
            frame_likeness: clip
                .pitch_correction_frame_likeness
                .unwrap_or(crate::state::DEFAULT_PITCH_CORRECTION_FRAME_LIKENESS),
            raw_points: points.clone(),
            points,
        };
        let frame_likeness = data.frame_likeness;
        Self::regroup_pitch_correction_frames(&mut data, frame_likeness);
        data
    }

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
                detector: if clip.layers.is_empty() {
                    clip.pitch_correction_detector
                } else {
                    maolan_engine::message::PitchCorrectionDetector::Vespa
                },
            }
        };
        if !clip.layers.is_empty() {
            self.state.write().expect("state lock poisoned").message = format!(
                "Opened layered pitch correction for '{}'",
                request.clip_name
            );
            return Task::done(Message::ClipOpenPitchCorrectionFinished {
                request: request.clone(),
                result: Ok(Self::layered_pitch_correction_data(
                    &clip,
                    request.track_idx.clone(),
                    request.clip_idx,
                )),
            });
        }
        if request.detector == maolan_engine::message::PitchCorrectionDetector::Vespa {
            return self.start_vespa_separation(track_idx, clip_idx);
        }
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

    pub(in crate::gui) fn start_vespa_separation(
        &mut self,
        track_idx: String,
        clip_idx: usize,
    ) -> Task<Message> {
        if self.transport.playing {
            self.state.write().expect("state lock poisoned").message =
                "Clip pitch analysis is unavailable while playing or paused".to_string();
            return Task::none();
        }
        let Some(session_root) = self.session_dir.clone() else {
            self.state.write().expect("state lock poisoned").message =
                "Clip pitch analysis requires an opened/saved session".to_string();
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
        if !clip.layers.is_empty() {
            self.state.write().expect("state lock poisoned").message =
                "This clip is already separated".to_string();
            return Task::none();
        }
        let source_name = clip
            .pitch_correction_source_name
            .clone()
            .unwrap_or_else(|| clip.name.clone());
        let source_path = if std::path::Path::new(&source_name).is_absolute() {
            std::path::PathBuf::from(&source_name)
        } else {
            session_root.join(&source_name)
        };
        if !source_path.is_file() {
            self.state.write().expect("state lock poisoned").message =
                format!("Audio clip source is missing: {}", source_path.display());
            return Task::none();
        }
        let request = ClipVespaSeparationRequest {
            track_idx: track_idx.clone(),
            clip_idx,
            clip_name: clip.name.clone(),
            start: clip.start,
        };
        let output_directory = session_root.join("pitch").join(&clip.id).join("vespa");
        self.generate.clip_pitch_correction_in_progress = true;
        self.generate.clip_pitch_correction_progress = 0.0;
        self.generate.clip_pitch_correction_clip_name = clip.name.clone();
        self.generate.clip_pitch_correction_operation = Some("Starting VESPA".to_string());
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.generate.vespa_cancel = Some(cancel.clone());
        Task::run(
            {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                tokio::spawn(async move {
                    let progress_tx = tx.clone();
                    let progress_clip_name = request.clip_name.clone();
                    let output_for_result = output_directory.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        let mut worker =
                            maolan_vespa::VespaWorker::spawn(maolan_vespa::WorkerOptions {
                                cancel: Some(cancel),
                                ..maolan_vespa::WorkerOptions::default()
                            })
                            .map_err(|error| error.to_string())?;
                        let mut separation = maolan_vespa::SeparationRequest::new(
                            source_path,
                            output_directory.clone(),
                        );
                        separation.source_offset = clip.offset as u64;
                        separation.length_frames = Some(clip.length as u64);
                        let manifest = worker
                            .separate(separation, &mut |progress| {
                                let operation = progress.operation;
                                let phase_progress = match progress.phase.as_str() {
                                    "separation" => 0.55,
                                    "finalizing" => 0.9,
                                    _ => 0.15,
                                };
                                let _ =
                                    progress_tx.send(Message::ClipOpenPitchCorrectionProgress {
                                        clip_name: progress_clip_name.clone(),
                                        progress: phase_progress,
                                        operation: Some(operation),
                                    });
                            })
                            .map_err(|error| error.to_string())?;
                        worker.shutdown().map_err(|error| error.to_string())?;
                        Ok::<_, String>((manifest, output_for_result))
                    })
                    .await
                    .map_err(|error| error.to_string())
                    .and_then(|result| result);
                    let _ = tx.send(Message::ClipVespaSeparationFinished { request, result });
                });
                maolan_widgets::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
            |msg| msg,
        )
    }

    pub(in crate::gui) fn finish_vespa_separation(
        &mut self,
        request: ClipVespaSeparationRequest,
        result: Result<(maolan_vespa::SeparationManifest, std::path::PathBuf), String>,
    ) -> Task<Message> {
        self.generate.clip_pitch_correction_in_progress = false;
        self.generate.clip_pitch_correction_progress = 0.0;
        self.generate.clip_pitch_correction_clip_name.clear();
        self.generate.clip_pitch_correction_operation = None;
        self.generate.vespa_cancel = None;
        let original = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|t| t.name == request.track_idx)
                .and_then(|t| t.audio.clips.get(request.clip_idx))
                .cloned()
        };
        let Some(original) = original else {
            self.state.write().expect("state lock poisoned").message =
                "Vocal separation finished, but the original clip no longer exists".to_string();
            return Task::none();
        };
        if original.name != request.clip_name || original.start != request.start {
            self.state.write().expect("state lock poisoned").message =
                "Discarded stale vocal separation result".to_string();
            return Task::none();
        }
        let (manifest, output_directory) = match result {
            Ok(result) => result,
            Err(error) => {
                self.state.write().expect("state lock poisoned").message = format!(
                    "Vocal separation failed for '{}': {error}",
                    request.clip_name
                );
                return Task::none();
            }
        };
        let mut layered = crate::state::AudioClip::from_vespa_manifest(
            &manifest,
            &output_directory,
            original.name.clone(),
            original.start,
        );
        layered.id = original.id.clone();
        layered.offset = original.offset;
        layered.input_channel = original.input_channel;
        layered.muted = original.muted;
        layered.gain_db = original.gain_db;
        layered.pitch_correction_mode = original.pitch_correction_mode;
        layered.content_kind = original.content_kind;
        layered.fade_enabled = original.fade_enabled;
        layered.fade_in_samples = original.fade_in_samples;
        layered.fade_out_samples = original.fade_out_samples;
        layered.plugin_graph_json = original.plugin_graph_json.clone();
        layered.peaks_file = original.peaks_file.clone();
        if !original.peaks.is_empty() {
            let key = Self::audio_clip_key(
                &request.track_idx,
                &layered.name,
                layered.start,
                layered.length,
                layered.offset,
            );
            self.pending
                .pending_precomputed_peaks
                .insert(key, original.peaks.clone());
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.pitch_correction = Some(Self::layered_pitch_correction_data(
                &layered,
                request.track_idx.clone(),
                request.clip_idx,
            ));
            state.pitch_correction_active_layers = Some(
                layered
                    .layers
                    .iter()
                    .map(|layer| layer.id.clone())
                    .collect(),
            );
            state.pitch_correction_primary_layer = layered
                .layers
                .iter()
                .find(|layer| {
                    matches!(
                        layer.kind,
                        maolan_engine::message::AudioClipLayerKind::Separated
                    )
                })
                .map(|layer| layer.id.clone());
            state.pitch_correction_selected_points.clear();
            state.pitch_correction_dragging_points = None;
            state.pitch_correction_selecting_rect = None;
            state.view = View::PitchCorrection;
            state.message = format!(
                "Separated '{}' into {} vocal layers",
                request.clip_name,
                manifest.voices.len()
            );
        }
        let mode = layered.pitch_correction_mode;
        let update =
            self.replace_layered_clip(request.track_idx.clone(), request.clip_idx, layered);
        if mode == maolan_engine::message::PitchCorrectionMode::Resynth {
            let render = self.start_resynth_preview_render(request.track_idx, request.clip_idx);
            Task::batch([update, render])
        } else {
            update
        }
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
        raw_points: &[crate::state::PitchCorrectionPoint],
        vibrato_depth: f32,
    ) -> Result<usize, String> {
        let ppq = 480_u16;
        let ticks_per_second = 960_u64;
        let sample_rate = sample_rate.max(1) as u64;
        let mut midi_events = Vec::new();
        let mut layer_channels =
            std::collections::BTreeMap::<(Option<String>, Option<u64>), u8>::new();
        let mut next_channel = 1_u8;

        for point in points {
            if point.length_samples == 0 || !point.target_midi_pitch.is_finite() {
                continue;
            }
            let channel = *layer_channels
                .entry((point.layer_id.clone(), point.note_id))
                .or_insert_with(|| {
                    let channel = next_channel;
                    next_channel = next_channel.saturating_add(1).min(15);
                    channel
                });
            let key = point.target_midi_pitch.round().clamp(0.0, 127.0) as u8;
            let velocity = (point.clarity.clamp(0.0, 1.0) * 126.0).round() as u8 + 1;
            midi_events.push((
                point.start_sample as u64,
                false,
                key,
                velocity,
                channel,
                None,
            ));
            midi_events.push((
                point.start_sample.saturating_add(point.length_samples) as u64,
                true,
                key,
                0,
                channel,
                None,
            ));
        }
        for raw in raw_points {
            let Some(base) = points
                .iter()
                .filter(|point| point.layer_id == raw.layer_id && point.note_id == raw.note_id)
                .filter(|point| {
                    raw.start_sample >= point.start_sample
                        && raw.start_sample
                            <= point.start_sample.saturating_add(point.length_samples)
                })
                .min_by_key(|point| point.start_sample)
            else {
                continue;
            };
            let target = base.target_midi_pitch
                + (raw.detected_midi_pitch - base.detected_midi_pitch)
                    * vibrato_depth.clamp(0.0, 1.0);
            let semitones = (target - base.target_midi_pitch.round()).clamp(-2.0, 2.0);
            let bend = (8192.0 + semitones * 4096.0).round().clamp(0.0, 16383.0) as u16;
            let channel = *layer_channels
                .entry((raw.layer_id.clone(), raw.note_id))
                .or_insert_with(|| {
                    let channel = next_channel;
                    next_channel = next_channel.saturating_add(1).min(15);
                    channel
                });
            midi_events.push((raw.start_sample as u64, false, 0, 0, channel, Some(bend)));
        }

        midi_events.sort_by_key(|(sample, note_off, key, _, _, bend)| {
            let order = if bend.is_some() {
                0
            } else if *note_off {
                2
            } else {
                1
            };
            (*sample, order, *key)
        });

        let mut track_events = vec![midly::TrackEvent {
            delta: midly::num::u28::new(0),
            kind: midly::TrackEventKind::Meta(midly::MetaMessage::Tempo(midly::num::u24::new(
                500_000,
            ))),
        }];
        let mut prev_ticks = 0_u64;
        let mut note_count = 0usize;
        for (sample, note_off, key, velocity, channel, bend) in midi_events {
            let ticks = sample.saturating_mul(ticks_per_second) / sample_rate;
            let delta = ticks.saturating_sub(prev_ticks).min(u32::MAX as u64) as u32;
            prev_ticks = ticks;
            let message = if let Some(bend) = bend {
                midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::new(bend)),
                }
            } else if note_off {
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
                    channel: midly::num::u4::new(channel),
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

    fn correction_point_data(
        points: &[crate::state::PitchCorrectionPoint],
        raw_points: &[crate::state::PitchCorrectionPoint],
        layer_id: Option<&str>,
        vibrato_depth: f32,
    ) -> Vec<maolan_engine::message::PitchCorrectionPointData> {
        let belongs =
            |point: &&crate::state::PitchCorrectionPoint| point.layer_id.as_deref() == layer_id;
        if raw_points.is_empty() {
            return points
                .iter()
                .filter(belongs)
                .map(|point| maolan_engine::message::PitchCorrectionPointData {
                    note_id: point.note_id,
                    start_sample: point.start_sample,
                    length_samples: point.length_samples,
                    detected_midi_pitch: point.detected_midi_pitch,
                    target_midi_pitch: point.target_midi_pitch,
                    clarity: point.clarity,
                })
                .collect();
        }
        raw_points
            .iter()
            .filter(belongs)
            .map(|raw| {
                let base = points
                    .iter()
                    .filter(|point| {
                        point.layer_id.as_deref() == layer_id && point.note_id == raw.note_id
                    })
                    .filter(|point| {
                        raw.start_sample >= point.start_sample
                            && raw.start_sample
                                < point.start_sample.saturating_add(point.length_samples)
                    })
                    .min_by_key(|point| point.start_sample);
                let target = base.map_or(raw.target_midi_pitch, |base| {
                    base.target_midi_pitch
                        + (raw.detected_midi_pitch - base.detected_midi_pitch)
                            * vibrato_depth.clamp(0.0, 1.0)
                });
                maolan_engine::message::PitchCorrectionPointData {
                    note_id: raw.note_id,
                    start_sample: raw.start_sample,
                    length_samples: raw.length_samples,
                    detected_midi_pitch: raw.detected_midi_pitch,
                    target_midi_pitch: target,
                    clarity: raw.clarity,
                }
            })
            .collect()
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
            raw_points,
            layers,
            vibrato_depth,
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
                        pitch_correction.raw_points.clone(),
                        clip.layers.clone(),
                        state.pitch_correction_vibrato_depth,
                        pitch_correction.frame_likeness,
                        state.pitch_correction_inertia_ms.min(1000),
                        state.pitch_correction_formant_compensation,
                    )
                })
        })?;

        if !layers.is_empty() {
            let actions = layers
                .into_iter()
                .map(|layer| {
                    let layer_points = Self::correction_point_data(
                        &points,
                        &raw_points,
                        Some(layer.id.as_str()),
                        vibrato_depth,
                    );
                    Action::SetClipPitchCorrection {
                        track_name: track_name.clone(),
                        clip_index,
                        layer_id: Some(layer.id.clone()),
                        preview_name: layer.clip.pitch_correction_preview_name.clone(),
                        source_name: Some(layer.clip.name.clone()),
                        source_offset: Some(layer.clip.offset),
                        source_length: Some(layer.clip.length),
                        pitch_correction_points: layer_points,
                        pitch_correction_frame_likeness: Some(frame_likeness),
                        pitch_correction_inertia_ms: Some(inertia_ms),
                        pitch_correction_formant_compensation: Some(formant_compensation),
                    }
                })
                .collect();
            return Some(Action::ApplyGroupedActions(actions));
        }

        Some(Action::SetClipPitchCorrection {
            track_name,
            clip_index,
            layer_id: None,
            preview_name,
            source_name: Some(source_name),
            source_offset: Some(source_offset),
            source_length: Some(source_length),
            pitch_correction_points: Self::correction_point_data(
                &points,
                &raw_points,
                None,
                vibrato_depth,
            ),
            pitch_correction_frame_likeness: Some(frame_likeness),
            pitch_correction_inertia_ms: Some(inertia_ms),
            pitch_correction_formant_compensation: Some(formant_compensation),
        })
    }

    pub(in crate::gui) fn harmony_layer_from_source(
        source: &crate::state::AudioClipLayer,
        id: String,
        name: String,
        points: Vec<crate::state::PitchCorrectionPoint>,
        donor_point_indices: Vec<usize>,
    ) -> crate::state::AudioClipLayer {
        let mut clip = source.clip.clone();
        clip.id = crate::state::generate_clip_id();
        clip.pitch_correction_preview_name = None;
        clip.pitch_correction_points = points;
        clip.fade_enabled = false;
        clip.fade_in_samples = 0;
        clip.fade_out_samples = 0;
        crate::state::AudioClipLayer {
            id,
            name,
            role: source.role.clone(),
            color: source.color,
            kind: maolan_engine::message::AudioClipLayerKind::Harmony {
                source_layer_id: source.id.clone(),
            },
            muted: false,
            solo: false,
            donor_point_indices,
            clip,
        }
    }

    pub(in crate::gui) fn replace_layered_clip(
        &mut self,
        track_idx: String,
        clip_index: usize,
        clip: crate::state::AudioClip,
    ) -> Task<Message> {
        {
            let mut state = self.state.write().expect("state lock poisoned");
            if let Some(track) = state
                .tracks
                .iter_mut()
                .find(|track| track.name == track_idx)
                && let Some(slot) = track.audio.clips.get_mut(clip_index)
            {
                *slot = clip.clone();
            }
            state.pitch_correction = Some(Self::layered_pitch_correction_data(
                &clip,
                track_idx.clone(),
                clip_index,
            ));
            state.pitch_correction_selected_points.clear();
            state.pitch_correction_dragging_points = None;
            state.pitch_correction_selecting_rect = None;
        }
        self.send(Action::ApplyGroupedActions(vec![
            Action::RemoveClip {
                track_name: track_idx.clone(),
                kind: Kind::Audio,
                clip_indices: vec![clip_index],
            },
            Action::AddGroupedClip {
                track_name: track_idx,
                kind: Kind::Audio,
                audio_clip: Some(Box::new(Self::audio_clip_to_data(&clip))),
                midi_clip: None,
            },
        ]))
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
                for layer in &mut clip.layers {
                    layer.clip.pitch_correction_preview_name = None;
                }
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
        let clip_name = clip.name.clone();
        let clip_start = clip.start;
        let mut jobs = Vec::new();
        if clip.layers.is_empty() {
            if !clip.pitch_correction_points.is_empty() {
                jobs.push((None, clip.clone()));
            }
        } else {
            jobs.extend(clip.layers.into_iter().filter_map(|layer| {
                (!layer.clip.pitch_correction_points.is_empty())
                    .then_some((Some(layer.id), layer.clip))
            }));
        }
        if jobs.is_empty() {
            return Task::none();
        }
        self.generate.resynth_render_in_progress = true;
        Task::perform(
            async move {
                let result = async {
                    let mut previews = Vec::with_capacity(jobs.len());
                    for (layer_id, clip) in jobs {
                        let source_name = clip
                            .pitch_correction_source_name
                            .clone()
                            .unwrap_or_else(|| clip.name.clone());
                        let source_path = if std::path::Path::new(&source_name).is_absolute() {
                            std::path::PathBuf::from(&source_name)
                        } else {
                            session_root.join(&source_name)
                        };
                        let offset = clip.pitch_correction_source_offset.unwrap_or(clip.offset);
                        let length = clip.pitch_correction_source_length.unwrap_or(clip.length);
                        let (preview_name, frames, _) =
                            Maolan::render_audio_clip_pitch_correction_with_vocoder(
                                &source_path,
                                &session_root,
                                &clip.name,
                                offset,
                                length,
                                &clip.pitch_correction_points,
                                |_, _| {},
                            )
                            .await
                            .map_err(|error| error.to_string())?;
                        previews.push((layer_id, preview_name, frames));
                    }
                    Ok::<_, String>(previews)
                }
                .await;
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
