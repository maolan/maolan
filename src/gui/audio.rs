use super::*;

impl Maolan {
    pub(super) async fn decode_audio_to_f32_interleaved_with_progress<F>(
        path: &Path,
        mut progress_callback: F,
    ) -> std::io::Result<(Vec<f32>, usize, u32)>
    where
        F: FnMut(f32),
    {
        let result = decode_audio_to_f32_interleaved_sync(path);
        progress_callback(1.0);
        result
    }

    pub(super) async fn resample_audio_interleaved_with_progress<F>(
        samples: &[f32],
        channels: usize,
        from_rate: u32,
        to_rate: u32,
        mut progress_callback: F,
    ) -> std::io::Result<Vec<f32>>
    where
        F: FnMut(f32),
    {
        if from_rate == to_rate {
            progress_callback(1.0);
            return Ok(samples.to_vec());
        }

        use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
        use rubato::{
            Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
            WindowFunction,
        };

        let params = SincInterpolationParameters {
            f_cutoff: Some(0.95),
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 256,
            ..SincInterpolationParameters::new(256, WindowFunction::BlackmanHarris2)
        };

        progress_callback(0.1);

        let frames = samples.len() / channels.max(1);
        let mut resampler = Async::<f32>::new_sinc(
            to_rate as f64 / from_rate as f64,
            2.0,
            &params,
            frames.clamp(1, 8192),
            channels.max(1),
            FixedAsync::Input,
        )
        .map_err(|e| io::Error::other(format!("Failed to create resampler: {e}")))?;

        progress_callback(0.2);
        tokio::task::yield_now().await;

        let mut channel_buffers: Vec<Vec<f32>> = vec![Vec::with_capacity(frames); channels];

        if channels == 2 {
            channel_buffers[0].resize(frames, 0.0);
            channel_buffers[1].resize(frames, 0.0);
            let (first, rest) = channel_buffers.split_at_mut(1);
            let (second, _) = rest.split_at_mut(1);
            maolan_engine::simd::deinterleave_stereo(&mut first[0], &mut second[0], samples);
        } else {
            for (i, &sample) in samples.iter().enumerate() {
                channel_buffers[i % channels].push(sample);
            }
        }

        progress_callback(0.5);
        tokio::task::yield_now().await;

        let input = SequentialSliceOfVecs::new(&channel_buffers, channels.max(1), frames)
            .map_err(|e| io::Error::other(format!("Resampler input error: {e}")))?;
        let resampled = resampler
            .process_all(&input, frames, None)
            .map_err(|e| io::Error::other(format!("Resampling failed: {e}")))?;

        progress_callback(1.0);
        Ok(resampled.take_data())
    }

    pub(super) async fn import_audio_to_session_wav_with_progress<F>(
        src_path: &Path,
        session_root: &Path,
        target_sample_rate: u32,
        mut progress_callback: F,
    ) -> std::io::Result<(String, usize, usize, ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        let stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let rel = Self::unique_import_rel_path(session_root, "audio", stem, "wav")?;
        let dst = session_root.join(&rel);

        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.6, Some("Decoding".to_string()));
            })
            .await?;

        progress_callback(0.6, None);
        tokio::task::yield_now().await;

        let final_samples = if sample_rate != target_sample_rate {
            let resample_msg = format!("Resampling {} Hz → {} Hz", sample_rate, target_sample_rate);
            Self::resample_audio_interleaved_with_progress(
                &samples,
                channels,
                sample_rate,
                target_sample_rate,
                |resample_progress| {
                    progress_callback(0.6 + resample_progress * 0.25, Some(resample_msg.clone()));
                },
            )
            .await?
        } else {
            samples
        };

        progress_callback(0.85, Some("Writing".to_string()));
        tokio::task::yield_now().await;

        Self::write_wav_f32(&dst, &final_samples, channels, target_sample_rate)?;

        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&dst)?;

        progress_callback(1.0, None);
        let frames = final_samples.len() / channels.max(1);
        Ok((rel, channels.max(1), frames.max(1), peaks))
    }

    pub(super) fn timestretch_params(
        stretch_ratio: f32,
        sample_rate: u32,
        channels: usize,
        _formant_compensation: bool,
    ) -> io::Result<timestretch::SessionConfig> {
        if channels > 2 {
            return Err(io::Error::other(format!(
                "Time stretching supports mono or stereo clips, got {channels} channels"
            )));
        }

        let tempo = timestretch::DurationRatio::new(stretch_ratio.max(0.01) as f64)
            .map_err(|e| io::Error::other(format!("Invalid time stretch ratio: {e}")))?
            .tempo();
        Ok(timestretch::SessionConfig {
            source_sample_rate: sample_rate,
            output_sample_rate: sample_rate,
            channels: channels.max(1),
            parameters: timestretch::Parameters::keylock(tempo),
            ..timestretch::SessionConfig::default()
        })
    }

    pub(super) fn fit_interleaved_frames(
        mut samples: Vec<f32>,
        channels: usize,
        frames: usize,
    ) -> Vec<f32> {
        let target_len = frames.saturating_mul(channels.max(1));
        samples.resize(target_len, 0.0);
        samples
    }

    pub(super) async fn stretch_audio_clip_with_timestretch(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        stretch_ratio: f32,
    ) -> io::Result<(String, usize)> {
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |_| {}).await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples to stretch",
                clip_name
            )));
        }

        let start_idx = start_frame * channels;
        let end_idx = start_idx + segment_frames * channels;
        let segment_samples = &samples[start_idx..end_idx];
        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel =
            Self::unique_import_rel_path(session_root, "audio", &format!("{stem}_stretch"), "wav")?;
        let output_path = session_root.join(&output_rel);

        let params = Self::timestretch_params(stretch_ratio, sample_rate, channels, true)?;
        let stretched = timestretch::render(segment_samples, params)
            .map_err(|e| io::Error::other(format!("Failed to stretch audio clip: {e}")))?
            .samples;
        tokio::task::yield_now().await;
        Self::write_wav_f32(&output_path, &stretched, channels, sample_rate)?;

        let output_frames = stretched.len() / channels;
        Ok((output_rel, output_frames.max(1)))
    }

    /// Lazily initialize (once per process) and share the neural F0 detector.
    /// The FCPE model is downloaded on first use; failure is cached so the
    /// download/GPU error is reported without being retried every analysis.
    pub(super) fn neural_pitch_detector()
    -> Result<std::sync::Arc<maolan_pitch::FcpeDetector>, String> {
        type SharedDetector = std::sync::Arc<maolan_pitch::FcpeDetector>;
        static DETECTOR: std::sync::OnceLock<
            std::sync::Mutex<Option<Result<SharedDetector, String>>>,
        > = std::sync::OnceLock::new();
        let mutex = DETECTOR.get_or_init(|| std::sync::Mutex::new(None));
        let mut slot = mutex.lock().map_err(|err| err.to_string())?;
        if let Some(result) = &*slot {
            return result.clone();
        }
        let result = (|| {
            let cache_dir = dirs::data_local_dir()
                .ok_or_else(|| "no local data directory".to_string())?
                .join("maolan")
                .join("models");
            let bpk = maolan_pitch::ensure_fcpe_model(&cache_dir).map_err(|e| format!("{e:#}"))?;
            let weights = maolan_pitch::load_fcpe_weights(&bpk).map_err(|e| format!("{e:#}"))?;
            Ok(std::sync::Arc::new(maolan_pitch::FcpeDetector::new(
                weights,
            )))
        })();
        *slot = Some(result.clone());
        result
    }

    /// Convert FCPE frames into the classic detector's point format: one point
    /// per voiced frame, unvoiced frames become gaps. Frame timestamps are
    /// already in source-rate samples (maolan-pitch rescales them).
    pub(super) fn fcpe_frames_to_pitch_points(
        frames: Vec<maolan_pitch::F0Frame>,
    ) -> Vec<PitchCorrectionPoint> {
        frames
            .iter()
            .enumerate()
            .filter_map(|(index, frame)| {
                let frequency = frame.frequency?;
                let midi_pitch = 69.0 + 12.0 * (frequency / 440.0).log2();
                if !midi_pitch.is_finite() {
                    return None;
                }
                let clamped = midi_pitch.clamp(0.0, f32::from(PITCH_MAX) + 0.999);
                let length_samples = frames
                    .get(index + 1)
                    .map(|next| next.time_samples.saturating_sub(frame.time_samples))
                    .unwrap_or(1)
                    .max(1);
                Some(PitchCorrectionPoint {
                    layer_id: None,
                    note_id: None,
                    start_sample: frame.time_samples,
                    length_samples,
                    detected_midi_pitch: clamped,
                    target_midi_pitch: clamped,
                    // FCPE confidence spans roughly 0.05..0.9 on voiced
                    // frames; the classic clarity is 0..1 as well.
                    clarity: frame.confidence.clamp(0.0, 1.0),
                })
            })
            .collect()
    }

    pub(super) fn refine_basic_pitch_onsets(
        notes: &[basic_pitch::NoteEvent],
        onset: &basic_pitch::Posteriorgram,
    ) -> Vec<basic_pitch::NoteEvent> {
        const LOOKBACK_FRAMES: usize = 4;
        const BASELINE_LOOKBACK_FRAMES: usize = 5;
        const MIN_PROMINENCE: f32 = 0.1;
        const LEADING_EDGE_RATIO: f32 = 0.2;
        const MAX_CHORD_START_SPREAD_FRAMES: usize = 12;
        const MIN_SHARED_ONSET: f32 = 0.5;

        let values = onset.as_slice();
        let bins = basic_pitch::constants::N_FREQ_BINS_NOTES;
        let activation = |bin: usize, frame: usize| {
            if frame < onset.n_frames() && bin < bins {
                values[frame * bins + bin]
            } else {
                0.0
            }
        };
        let is_peak = |bin: usize, frame: usize| {
            frame > 0
                && frame + 1 < onset.n_frames()
                && activation(bin, frame) >= MIN_SHARED_ONSET
                && activation(bin, frame) > activation(bin, frame - 1)
                && activation(bin, frame) > activation(bin, frame + 1)
        };
        let note_bin = |index: usize| {
            usize::from(notes[index].pitch)
                .checked_sub(usize::from(basic_pitch::constants::MIDI_OFFSET))
                .filter(|&bin| bin < bins)
        };

        let mut sorted = (0..notes.len()).collect::<Vec<_>>();
        sorted.sort_by_key(|&index| notes[index].start_frame);
        let mut shared =
            std::collections::BTreeMap::<usize, std::collections::BTreeSet<usize>>::new();
        for (left_position, &left) in sorted.iter().enumerate() {
            let earlier = notes[left].start_frame;
            let Some(left_bin) = note_bin(left) else {
                continue;
            };
            for &right in sorted.iter().skip(left_position + 1) {
                let later = notes[right].start_frame;
                if later.saturating_sub(earlier) > MAX_CHORD_START_SPREAD_FRAMES {
                    break;
                }
                let Some(right_bin) = note_bin(right) else {
                    continue;
                };
                for frame in earlier.saturating_sub(MAX_CHORD_START_SPREAD_FRAMES)..=earlier {
                    if activation(left_bin, frame) < MIN_SHARED_ONSET
                        || activation(right_bin, frame) < MIN_SHARED_ONSET
                    {
                        continue;
                    }
                    let peaks = usize::from(is_peak(left_bin, frame))
                        + usize::from(is_peak(right_bin, frame));
                    if peaks == 2 || (frame == earlier && peaks > 0) {
                        let group = shared.entry(frame).or_default();
                        group.insert(left);
                        group.insert(right);
                    }
                }
            }
        }

        let mut shared = shared
            .into_iter()
            .filter(|(_, indices)| indices.len() > 1)
            .collect::<Vec<_>>();
        shared.sort_by(|(left_frame, left), (right_frame, right)| {
            right
                .len()
                .cmp(&left.len())
                .then_with(|| left_frame.cmp(right_frame))
        });
        let mut refined = notes.to_vec();
        let mut assigned = vec![false; notes.len()];
        for (frame, indices) in shared {
            if indices.iter().any(|&index| assigned[index])
                || indices
                    .iter()
                    .all(|&index| notes[index].start_frame == frame)
            {
                continue;
            }
            let start_s = basic_pitch::notes::frame_to_time(frame);
            for index in indices {
                refined[index].start_s = start_s;
                assigned[index] = true;
            }
        }

        let mut groups = std::collections::BTreeMap::<usize, Vec<usize>>::new();
        for (index, note) in notes.iter().enumerate() {
            if !assigned[index] {
                groups.entry(note.start_frame).or_default().push(index);
            }
        }
        for (start_frame, indices) in groups {
            let first = start_frame.saturating_sub(LOOKBACK_FRAMES);
            let baseline_first = start_frame.saturating_sub(BASELINE_LOOKBACK_FRAMES);
            let leading_edge = indices
                .iter()
                .filter_map(|&index| {
                    let bin = note_bin(index)?;
                    if start_frame >= onset.n_frames() {
                        return None;
                    }
                    let activation = |frame: usize| values[frame * bins + bin];
                    let peak = activation(start_frame);
                    let baseline = (baseline_first..=start_frame)
                        .map(activation)
                        .fold(f32::INFINITY, f32::min);
                    let prominence = peak - baseline;
                    if prominence < MIN_PROMINENCE {
                        return None;
                    }
                    let threshold = baseline + prominence * LEADING_EDGE_RATIO;
                    let mut leading = start_frame;
                    for frame in (first..start_frame).rev() {
                        if activation(frame) < threshold {
                            break;
                        }
                        leading = frame;
                    }
                    (leading < start_frame).then_some(leading)
                })
                .min();
            if let Some(leading_edge) = leading_edge {
                let start_s = basic_pitch::notes::frame_to_time(leading_edge);
                for index in indices {
                    refined[index].start_s = start_s;
                }
            }
        }
        refined
    }

    pub(super) fn basic_pitch_notes_to_pitch_points(
        notes: &[basic_pitch::NoteEvent],
        sample_rate: u32,
        clip_length_samples: usize,
    ) -> Vec<PitchCorrectionPoint> {
        let mut points = Vec::new();
        for (note_index, note) in notes.iter().enumerate() {
            let note_id = Some(note_index as u64);
            let clarity = note.amplitude.clamp(0.0, 1.0);
            let add_point = |start_s: f64,
                             end_s: f64,
                             detected_midi_pitch: f32,
                             points: &mut Vec<PitchCorrectionPoint>| {
                let start_sample = (start_s.max(0.0) * f64::from(sample_rate)).round() as usize;
                let end_sample = ((end_s.max(0.0) * f64::from(sample_rate)).round() as usize)
                    .min(clip_length_samples);
                if start_sample >= end_sample || !detected_midi_pitch.is_finite() {
                    return;
                }
                let detected_midi_pitch =
                    detected_midi_pitch.clamp(0.0, f32::from(PITCH_MAX) + 0.999);
                points.push(PitchCorrectionPoint {
                    layer_id: None,
                    note_id,
                    start_sample,
                    length_samples: end_sample - start_sample,
                    detected_midi_pitch,
                    target_midi_pitch: detected_midi_pitch,
                    clarity,
                });
            };

            if let Some(pitch_bends) = note.pitch_bends.as_ref().filter(|bends| !bends.is_empty()) {
                for (frame_offset, &bend) in pitch_bends.iter().enumerate() {
                    let frame = note.start_frame + frame_offset;
                    let start_s = if frame_offset == 0 {
                        note.start_s
                    } else {
                        basic_pitch::notes::frame_to_time(frame)
                    };
                    let end_s = if frame_offset + 1 < pitch_bends.len() {
                        basic_pitch::notes::frame_to_time(frame + 1)
                    } else {
                        note.end_s
                    };
                    add_point(
                        start_s,
                        end_s,
                        f32::from(note.pitch) + bend as f32 / 3.0,
                        &mut points,
                    );
                }
            } else {
                add_point(note.start_s, note.end_s, f32::from(note.pitch), &mut points);
            }
        }
        points
    }

    pub(super) fn analyze_audio_clip_basic_pitch(
        src_path: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        frame_likeness: f32,
    ) -> io::Result<PitchCorrectionData> {
        let (samples, channels, sample_rate) = decode_audio_to_f32_interleaved_sync(src_path)?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames < 256 {
            return Err(io::Error::other(format!(
                "Audio clip '{clip_name}' is too short for pitch analysis"
            )));
        }
        let mono = (0..segment_frames)
            .map(|frame| {
                let base = (start_frame + frame) * channels;
                samples[base..base + channels].iter().sum::<f32>() / channels as f32
            })
            .collect::<Vec<_>>();
        let analysis = maolan_pitch::resample::resample_to(
            &mono,
            sample_rate,
            basic_pitch::constants::AUDIO_SAMPLE_RATE,
        )
        .map_err(|error| {
            io::Error::other(format!("Failed to resample for Basic Pitch: {error:#}"))
        })?;
        let threads = std::thread::available_parallelism().unwrap_or(std::num::NonZeroUsize::MIN);
        let transcriber = basic_pitch::BasicPitch::new()
            .map_err(|error| io::Error::other(format!("Failed to load Basic Pitch: {error}")))?
            .with_threads(threads);
        let params = basic_pitch::NoteParams {
            bend_offset: -1,
            ..basic_pitch::NoteParams::default()
        };
        let transcription = transcriber
            .transcribe_with(&analysis, &params)
            .map_err(|error| {
                io::Error::other(format!("Basic Pitch transcription failed: {error}"))
            })?;
        let notes = Self::refine_basic_pitch_onsets(
            &transcription.notes,
            &transcription.posteriorgrams.onset,
        );
        let raw_points =
            Self::basic_pitch_notes_to_pitch_points(&notes, sample_rate, segment_frames);
        if raw_points.is_empty() {
            return Err(io::Error::other(format!(
                "No stable notes detected in '{clip_name}'"
            )));
        }
        let mut pitch_correction = PitchCorrectionData {
            track_idx: String::new(),
            clip_index: 0,
            clip_name: clip_name.to_string(),
            clip_length_samples: segment_frames,
            frame_likeness,
            raw_points,
            points: Vec::new(),
        };
        Self::regroup_pitch_correction_frames(&mut pitch_correction, frame_likeness);
        Ok(pitch_correction)
    }

    pub(super) async fn analyze_audio_clip_pitch_correction<F>(
        src_path: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        frame_likeness: f32,
        detector: maolan_engine::message::PitchCorrectionDetector,
        mut progress_callback: F,
    ) -> io::Result<PitchCorrectionData>
    where
        F: FnMut(f32, Option<String>),
    {
        if detector == maolan_engine::message::PitchCorrectionDetector::BasicPitch {
            progress_callback(0.1, Some("Transcribing polyphonic notes".to_string()));
            let result = tokio::task::spawn_blocking({
                let src_path = src_path.to_path_buf();
                let clip_name = clip_name.to_string();
                move || {
                    Self::analyze_audio_clip_basic_pitch(
                        &src_path,
                        &clip_name,
                        offset,
                        length,
                        frame_likeness,
                    )
                }
            })
            .await
            .map_err(|error| io::Error::other(format!("Basic Pitch task failed: {error}")))??;
            progress_callback(1.0, Some("Transcription complete".to_string()));
            return Ok(result);
        }
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.55, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames < 256 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for pitch analysis",
                clip_name
            )));
        }

        let mut mono = Vec::with_capacity(segment_frames);
        for frame_idx in 0..segment_frames {
            let base = (start_frame + frame_idx) * channels;
            let sample = (0..channels)
                .map(|channel| samples[base + channel])
                .sum::<f32>()
                / channels as f32;
            mono.push(sample);
        }
        progress_callback(0.60, Some("Preparing analysis".to_string()));

        let analysis_size = 2048usize.min(mono.len().next_power_of_two() / 2).max(256);
        let analysis_size = analysis_size.min(mono.len());
        let analysis_size = analysis_size
            .next_power_of_two()
            .min(mono.len().next_power_of_two());
        let analysis_size = analysis_size.min(mono.len());
        let analysis_size = analysis_size.clamp(256, 4096);
        if mono.len() < analysis_size {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for pitch analysis",
                clip_name
            )));
        }
        let hop_size = (analysis_size / 4).max(64);
        let detected: Vec<PitchCorrectionPoint> = match detector {
            maolan_engine::message::PitchCorrectionDetector::BasicPitch => {
                unreachable!("Basic Pitch analysis returns before frame detection")
            }
            maolan_engine::message::PitchCorrectionDetector::Neural => {
                progress_callback(0.60, Some("Loading pitch model".to_string()));
                let neural = Self::neural_pitch_detector().map_err(io::Error::other)?;
                let frames = neural.detect_f0(&mono, sample_rate, |detect_progress| {
                    progress_callback(
                        0.60 + detect_progress.clamp(0.0, 1.0) * 0.40,
                        Some("Detecting pitch".to_string()),
                    );
                });
                let points = Self::fcpe_frames_to_pitch_points(frames);
                if points.is_empty() {
                    return Err(io::Error::other(format!(
                        "No stable pitch detected in '{}'",
                        clip_name
                    )));
                }
                points
            }
            maolan_engine::message::PitchCorrectionDetector::Classic => {
                let padding = analysis_size / 2;
                let mut detector = McLeodDetector::new(analysis_size, padding);
                let mut detected = Vec::<PitchCorrectionPoint>::new();
                let mut cursor = 0usize;
                let total_windows =
                    ((mono.len().saturating_sub(analysis_size)) / hop_size).max(1) + 1;
                let mut window_index = 0usize;
                while cursor + analysis_size <= mono.len() {
                    let window: Vec<f64> = mono[cursor..cursor + analysis_size]
                        .iter()
                        .map(|sample| *sample as f64)
                        .collect();
                    if let Some(pitch) =
                        detector.get_pitch(&window, sample_rate as usize, 5.0f64, 0.7f64)
                        && pitch.frequency.is_finite()
                        && pitch.frequency > 0.0
                    {
                        let midi_pitch = 69.0 + 12.0 * (pitch.frequency as f32 / 440.0).log2();
                        if midi_pitch.is_finite() {
                            detected.push(PitchCorrectionPoint {
                                layer_id: None,
                                note_id: None,
                                start_sample: cursor,
                                length_samples: hop_size
                                    .min(mono.len().saturating_sub(cursor))
                                    .max(1),
                                detected_midi_pitch: midi_pitch
                                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999),
                                target_midi_pitch: midi_pitch
                                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999),
                                clarity: pitch.clarity as f32,
                            });
                        }
                    }
                    window_index = window_index.saturating_add(1);
                    let analysis_progress = window_index as f32 / total_windows as f32;
                    progress_callback(
                        0.60 + analysis_progress.clamp(0.0, 1.0) * 0.40,
                        Some("Detecting pitch".to_string()),
                    );
                    cursor = cursor.saturating_add(hop_size);
                }
                detected
            }
            maolan_engine::message::PitchCorrectionDetector::Vespa => {
                return Err(io::Error::other(
                    "VESPA analysis requires the layered clip separation workflow",
                ));
            }
        };
        if detected.is_empty() {
            return Err(io::Error::other(format!(
                "No stable pitch detected in '{}'",
                clip_name
            )));
        }
        let frame_likeness = frame_likeness.clamp(0.05, 2.0);
        let raw_points = detected;
        let points =
            Self::merge_adjacent_pitch_fragments(raw_points.clone(), frame_likeness, hop_size);
        Ok(PitchCorrectionData {
            track_idx: String::new(),
            clip_index: 0,
            clip_name: clip_name.to_string(),
            clip_length_samples: length.max(1),
            frame_likeness,
            raw_points,
            points,
        })
    }

    pub(super) fn regroup_pitch_correction_frames(
        pitch_correction: &mut PitchCorrectionData,
        frame_likeness: f32,
    ) {
        let clamped = frame_likeness.clamp(0.05, 2.0);
        let max_gap_samples = pitch_correction
            .raw_points
            .iter()
            .map(|point| point.length_samples)
            .min()
            .unwrap_or(1)
            .max(1);
        pitch_correction.frame_likeness = clamped;
        let mut groups = std::collections::BTreeMap::<
            (Option<String>, Option<u64>),
            Vec<PitchCorrectionPoint>,
        >::new();
        for point in &pitch_correction.raw_points {
            groups
                .entry((point.layer_id.clone(), point.note_id))
                .or_default()
                .push(point.clone());
        }
        pitch_correction.points = groups
            .into_values()
            .flat_map(|points| {
                Self::merge_adjacent_pitch_fragments(points, clamped, max_gap_samples)
            })
            .collect();
        pitch_correction
            .points
            .sort_by_key(|point| point.start_sample);
    }

    pub(super) fn merge_adjacent_pitch_fragments(
        mut points: Vec<PitchCorrectionPoint>,
        max_pitch_delta: f32,
        max_gap_samples: usize,
    ) -> Vec<PitchCorrectionPoint> {
        if points.len() <= 1 {
            return points;
        }
        points.sort_by_key(|point| point.start_sample);
        let mut merged = Vec::with_capacity(points.len());
        let mut points_iter = points.into_iter();
        let Some(mut current) = points_iter.next() else {
            return merged;
        };
        let mut reference_detected = current.detected_midi_pitch;
        let mut reference_target = current.target_midi_pitch;

        for point in points_iter {
            let current_end = current.start_sample.saturating_add(current.length_samples);
            let gap = point.start_sample.saturating_sub(current_end);
            let detected_delta = (reference_detected - point.detected_midi_pitch).abs();
            let target_delta = (reference_target - point.target_midi_pitch).abs();

            if gap <= max_gap_samples
                && detected_delta <= max_pitch_delta
                && target_delta <= max_pitch_delta
            {
                let left_weight = (current.length_samples as f32) * current.clarity.max(0.05);
                let right_weight = (point.length_samples as f32) * point.clarity.max(0.05);
                let total_weight = (left_weight + right_weight).max(f32::EPSILON);
                let merged_end = point.start_sample.saturating_add(point.length_samples);
                current.length_samples = merged_end.saturating_sub(current.start_sample);
                current.detected_midi_pitch = ((current.detected_midi_pitch * left_weight)
                    + (point.detected_midi_pitch * right_weight))
                    / total_weight;
                current.target_midi_pitch = ((current.target_midi_pitch * left_weight)
                    + (point.target_midi_pitch * right_weight))
                    / total_weight;
                current.clarity = ((current.clarity * left_weight)
                    + (point.clarity * right_weight))
                    / total_weight;
            } else {
                merged.push(current);
                reference_detected = point.detected_midi_pitch;
                reference_target = point.target_midi_pitch;
                current = point;
            }
        }

        merged.push(current);
        merged
    }

    /// Lazily initialize (once per process) and share the neural vocoder used
    /// for resynthesis renders. The model is downloaded on first use.
    pub(super) fn neural_vocoder() -> Result<std::sync::Arc<maolan_pitch::PcNsfHifiGan>, String> {
        type SharedVocoder = std::sync::Arc<maolan_pitch::PcNsfHifiGan>;
        static VOCODER: std::sync::OnceLock<
            std::sync::Mutex<Option<Result<SharedVocoder, String>>>,
        > = std::sync::OnceLock::new();
        let mutex = VOCODER.get_or_init(|| std::sync::Mutex::new(None));
        let mut slot = mutex.lock().map_err(|err| err.to_string())?;
        if let Some(result) = &*slot {
            return result.clone();
        }
        let result = (|| {
            let cache_dir = dirs::data_local_dir()
                .ok_or_else(|| "no local data directory".to_string())?
                .join("maolan")
                .join("models");
            let bpk = maolan_pitch::ensure_pc_nsf_hifigan_model(&cache_dir)
                .map_err(|e| format!("{e:#}"))?;
            let weights =
                maolan_pitch::load_pc_nsf_hifigan_weights(&bpk).map_err(|e| format!("{e:#}"))?;
            Ok(std::sync::Arc::new(maolan_pitch::PcNsfHifiGan::new(
                weights,
            )))
        })();
        *slot = Some(result.clone());
        result
    }

    /// Render pitch correction by neural resynthesis (PC-NSF-HiFiGAN): the
    /// clip's mel spectrogram carries the timbre, the edited target pitches
    /// become the sung f0 contour. Unvoiced gaps hold the surrounding target
    /// pitch (the vocoder has no unvoiced state). Output is always 44.1 kHz
    /// mono, written as the clip's pitch-correction preview.
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn render_audio_clip_pitch_correction_with_vocoder<F>(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        points: &[PitchCorrectionPoint],
        mut progress_callback: F,
    ) -> io::Result<(String, usize, crate::state::ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        const VOCODER_SAMPLE_RATE: u32 = 44_100;
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.45, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples for pitch correction",
                clip_name
            )));
        }
        let mono: Vec<f32> = (0..segment_frames)
            .map(|frame_idx| {
                let base = (start_frame + frame_idx) * channels;
                (0..channels)
                    .map(|channel| samples[base + channel])
                    .sum::<f32>()
                    / channels as f32
            })
            .collect();
        progress_callback(0.50, Some("Preparing source".to_string()));
        tokio::task::yield_now().await;

        let mono = maolan_pitch::resample::resample_to(&mono, sample_rate, VOCODER_SAMPLE_RATE)
            .map_err(|e| io::Error::other(format!("Failed to resample for resynthesis: {e:#}")))?;
        let mel = maolan_pitch::vmel::wav_to_mel(&mono);
        if mel.is_empty() {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for resynthesis",
                clip_name
            )));
        }
        progress_callback(0.60, Some("Synthesizing".to_string()));
        tokio::task::yield_now().await;

        let mut sorted: Vec<&PitchCorrectionPoint> = points.iter().collect();
        sorted.sort_by_key(|point| point.start_sample);
        let scale = sample_rate as f64 / VOCODER_SAMPLE_RATE as f64;
        let midi_to_hz =
            |midi: f32| 440.0 * 2.0_f32.powf((midi.clamp(0.0, f32::from(PITCH_MAX)) - 69.0) / 12.0);
        let fallback = sorted
            .first()
            .map(|point| midi_to_hz(point.target_midi_pitch))
            .unwrap_or(220.0);
        let mut f0_hz = Vec::with_capacity(mel.len());
        let mut current = fallback;
        let mut point_idx = 0usize;
        for frame in 0..mel.len() {
            let t_src = ((frame * 512) as f64 * scale) as usize;
            while point_idx < sorted.len()
                && t_src
                    >= sorted[point_idx]
                        .start_sample
                        .saturating_add(sorted[point_idx].length_samples)
            {
                point_idx = point_idx.saturating_add(1);
            }
            if let Some(point) = sorted.get(point_idx)
                && t_src >= point.start_sample
            {
                current = midi_to_hz(point.target_midi_pitch);
            }
            f0_hz.push(current.max(1.0));
        }

        let vocoder = Self::neural_vocoder().map_err(io::Error::other)?;
        let rendered = vocoder.synthesize(&mel, &f0_hz);
        if rendered.is_empty() {
            return Err(io::Error::other(format!(
                "Resynthesis produced no audio for '{clip_name}'"
            )));
        }
        progress_callback(0.90, Some("Writing preview".to_string()));

        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel = Self::unique_import_rel_path(
            session_root,
            "audio",
            &format!("{stem}_resynthesized"),
            "wav",
        )?;
        let output_path = session_root.join(&output_rel);
        Self::write_wav_f32(&output_path, &rendered, 1, VOCODER_SAMPLE_RATE)?;
        let output_frames = rendered.len();
        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&output_path)?;
        progress_callback(1.0, Some("Complete".to_string()));
        Ok((output_rel, output_frames.max(1), peaks))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn render_audio_clip_pitch_correction_with_timestretch<F>(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        points: &[PitchCorrectionPoint],
        inertia_ms: u16,
        formant_compensation: bool,
        mut progress_callback: F,
    ) -> io::Result<(String, usize, crate::state::ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.45, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples for pitch correction",
                clip_name
            )));
        }
        let start_idx = start_frame * channels;
        let end_idx = start_idx + segment_frames * channels;
        let segment_samples = &samples[start_idx..end_idx];
        progress_callback(0.50, Some("Preparing source".to_string()));
        tokio::task::yield_now().await;

        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel = Self::unique_import_rel_path(
            session_root,
            "audio",
            &format!("{stem}_pitch_corrected"),
            "wav",
        )?;
        let output_path = session_root.join(&output_rel);

        let mut pitch_events = Vec::new();
        if points.is_empty() {
            pitch_events.push((0, 0.0));
        } else {
            let mut sorted_points = points.to_vec();
            sorted_points.sort_by_key(|point| point.start_sample);
            let inertia_frames = ((sample_rate as u64 * inertia_ms as u64) / 1000) as usize;
            let mut previous_shift =
                sorted_points[0].target_midi_pitch - sorted_points[0].detected_midi_pitch;
            if sorted_points[0].start_sample > 0 {
                pitch_events.push((0, previous_shift));
            }
            for point in sorted_points {
                let start_sample = point.start_sample.min(segment_frames.saturating_sub(1));
                let target_shift = point.target_midi_pitch - point.detected_midi_pitch;
                if inertia_frames == 0 || (target_shift - previous_shift).abs() <= f32::EPSILON {
                    pitch_events.push((start_sample, target_shift));
                } else {
                    pitch_events.push((start_sample, previous_shift));
                    let glide_end = start_sample
                        .saturating_add(inertia_frames)
                        .min(segment_frames.saturating_sub(1));
                    if glide_end > start_sample {
                        pitch_events.push((glide_end, target_shift));
                    } else {
                        pitch_events.push((start_sample, target_shift));
                    }
                }
                previous_shift = target_shift;
            }
        }

        pitch_events.sort_by_key(|(sample, _)| *sample);
        pitch_events.dedup_by_key(|(sample, _)| *sample);
        if pitch_events.first().is_none_or(|(sample, _)| *sample != 0) {
            pitch_events.insert(0, (0, 0.0));
        }
        progress_callback(0.60, Some("Rendering".to_string()));
        tokio::task::yield_now().await;

        let base_params =
            Self::timestretch_params(1.0, sample_rate, channels, formant_compensation)?;
        let mut rendered = Vec::with_capacity(segment_samples.len());
        for (index, (event_start, semitones)) in pitch_events.iter().copied().enumerate() {
            let event_end = pitch_events
                .get(index + 1)
                .map(|(sample, _)| *sample)
                .unwrap_or(segment_frames)
                .min(segment_frames);
            if event_end <= event_start {
                continue;
            }
            let chunk_start = event_start * channels;
            let chunk_frames = event_end - event_start;
            let chunk_end = chunk_start + chunk_frames * channels;
            let chunk = &segment_samples[chunk_start..chunk_end];
            let corrected = if semitones.abs() <= f32::EPSILON {
                chunk.to_vec()
            } else {
                let pitch_factor = 2.0_f64.powf(semitones as f64 / 12.0);
                let mut params = base_params.clone();
                params.parameters.pitch = timestretch::PitchRatio::new(pitch_factor)
                    .map_err(|e| io::Error::other(format!("Invalid pitch ratio: {e}")))?;
                timestretch::render(chunk, params)
                    .map_err(|e| {
                        io::Error::other(format!("Failed to render pitch correction: {e}"))
                    })?
                    .samples
            };
            rendered.extend(Self::fit_interleaved_frames(
                corrected,
                channels,
                chunk_frames,
            ));
        }

        Self::write_wav_f32(&output_path, &rendered, channels, sample_rate)?;
        let output_frames = rendered.len() / channels;
        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&output_path)?;
        progress_callback(1.0, Some("Complete".to_string()));
        Ok((output_rel, output_frames.max(1), peaks))
    }
}
