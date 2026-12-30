use super::*;

impl Maolan {
    pub(super) async fn export_session<F>(
        options: &ExportSessionOptions,
        cancel: &Arc<AtomicBool>,
        bounce_notify: Option<Arc<tokio::sync::Notify>>,
        mut progress_callback: F,
    ) -> std::io::Result<()>
    where
        F: FnMut(f32, Option<String>),
    {
        let export_path = options.export_path.as_path();
        let sample_rate = options.sample_rate;
        let export_formats = options.formats.clone();
        let bit_depth = options.bit_depth;
        let dither = options.dither;
        let realtime_fallback = options.realtime_fallback;
        let normalize = options.normalize;
        let normalize_target_dbfs = options.normalize_target_dbfs;
        let normalize_mode = options.normalize_mode;
        let normalize_target_lufs = options.normalize_target_lufs;
        let normalize_true_peak_dbtp = options.normalize_true_peak_dbtp;
        let normalize_tp_limiter = options.normalize_tp_limiter;
        let master_limiter = options.master_limiter;
        let master_limiter_ceiling_dbtp = options.master_limiter_ceiling_dbtp;
        let render_mode = options.render_mode;
        let selected_hw_out_ports = options.selected_hw_out_ports.clone();
        let state = options.state.clone();
        let session_root = options.session_root.as_path();

        progress_callback(0.0, Some("Analyzing tracks".to_string()));
        tokio::task::yield_now().await;

        let (mut tracks, connections, total_length, selected_tracks) = {
            let state = state.read().expect("state lock poisoned");
            let mut max_length = 0_usize;
            let tracks_data: Vec<_> = state
                .tracks
                .iter()
                .map(|track| {
                    let mut track_max = 0_usize;
                    for clip in &track.audio.clips {
                        let clip_end = clip.start + clip.length;
                        track_max = track_max.max(clip_end);
                    }
                    max_length = max_length.max(track_max);
                    ExportTrackData {
                        name: track.name.clone(),
                        level: track.level,
                        balance: track.balance,
                        muted: track.muted,
                        soloed: track.soloed,
                        output_ports: track.audio.outs.max(1),
                        is_folder: track.is_folder,
                        parent_track: track.parent_track.clone(),
                        clips: track.audio.clips.clone(),
                    }
                })
                .collect();
            (
                tracks_data,
                state.connections.clone(),
                max_length,
                options.selected_tracks.clone(),
            )
        };

        {
            let mut handles = Vec::new();
            // Resynthesized clips already have their corrected audio rendered
            // as the preview; export it directly instead of re-rendering with
            // timestretch. Applied after the render handles complete.
            let mut direct_previews: Vec<(usize, usize, String, usize)> = Vec::new();
            for (track_idx, track) in tracks.iter().enumerate() {
                for (clip_idx, clip) in track.clips.iter().enumerate() {
                    if clip.pitch_correction_points.is_empty() {
                        continue;
                    }
                    if clip.pitch_correction_mode
                        == maolan_engine::message::PitchCorrectionMode::Resynth
                        && let Some(preview_name) = clip.pitch_correction_preview_name.clone()
                    {
                        let preview_path = if std::path::PathBuf::from(&preview_name).is_absolute()
                        {
                            std::path::PathBuf::from(&preview_name)
                        } else {
                            session_root.join(&preview_name)
                        };
                        if preview_path.exists()
                            && let Ok(preview_frames) =
                                Self::audio_clip_source_length(&preview_path)
                        {
                            direct_previews.push((
                                track_idx,
                                clip_idx,
                                preview_name,
                                preview_frames,
                            ));
                            continue;
                        }
                    }
                    let source_name = clip
                        .pitch_correction_source_name
                        .clone()
                        .unwrap_or_else(|| clip.name.clone());
                    let source_path = if std::path::PathBuf::from(&source_name).is_absolute() {
                        std::path::PathBuf::from(&source_name)
                    } else {
                        session_root.join(&source_name)
                    };
                    let clip_name = clip.name.clone();
                    let offset = clip.pitch_correction_source_offset.unwrap_or(clip.offset);
                    let length = clip.pitch_correction_source_length.unwrap_or(clip.length);
                    let points = clip.pitch_correction_points.clone();
                    let inertia_ms = clip.pitch_correction_inertia_ms.unwrap_or(100);
                    let formant = clip.pitch_correction_formant_compensation.unwrap_or(true);
                    let session_root = session_root.to_path_buf();
                    handles.push(tokio::spawn(async move {
                        let result = Maolan::render_audio_clip_pitch_correction_with_timestretch(
                            &source_path,
                            &session_root,
                            &clip_name,
                            offset,
                            length,
                            &points,
                            inertia_ms,
                            formant,
                            |_, _| {},
                        )
                        .await;
                        (track_idx, clip_idx, result)
                    }));
                }
            }
            if !handles.is_empty() {
                progress_callback(0.02, Some("Rendering pitch correction...".to_string()));
                tokio::task::yield_now().await;
                for handle in handles {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(io::Error::other("Export cancelled".to_string()));
                    }
                    let (track_idx, clip_idx, result) = handle.await.map_err(|e| {
                        io::Error::other(format!("Pitch correction task panicked: {e}"))
                    })?;
                    let (rendered_name, rendered_length, _) = result
                        .map_err(|e| io::Error::other(format!("Pitch correction failed: {e}")))?;
                    tracks[track_idx].clips[clip_idx].name = rendered_name;
                    tracks[track_idx].clips[clip_idx].offset = 0;
                    tracks[track_idx].clips[clip_idx].length = rendered_length.max(1);
                    tracks[track_idx].clips[clip_idx]
                        .pitch_correction_points
                        .clear();
                }
            }
            for (track_idx, clip_idx, preview_name, preview_frames) in direct_previews {
                tracks[track_idx].clips[clip_idx].name = preview_name;
                tracks[track_idx].clips[clip_idx].offset = 0;
                tracks[track_idx].clips[clip_idx].length = preview_frames.max(1);
                tracks[track_idx].clips[clip_idx]
                    .pitch_correction_points
                    .clear();
            }
        }

        if total_length == 0 {
            return Err(io::Error::other(
                "No audio clips found. Nothing to export.".to_string(),
            ));
        }
        let (range_start, range_end) = match options.export_range {
            ExportRange::Session => options.session_range,
            ExportRange::Loop => options.loop_range,
            ExportRange::Punch => options.punch_range,
            ExportRange::All => Some((0, total_length)),
        }
        .ok_or_else(|| {
            io::Error::other(format!(
                "The selected export range ({}) is not available",
                options.export_range
            ))
        })?;
        if range_end <= range_start {
            return Err(io::Error::other("Export range must have a positive length"));
        }
        if export_formats.is_empty() {
            return Err(io::Error::other("Select at least one export format"));
        }

        let stem_mode_label = if matches!(render_mode, ExportRenderMode::StemsPreFader) {
            "pre"
        } else {
            "post"
        };
        let export_parent = export_path.parent().unwrap_or_else(|| Path::new("."));
        let export_stem = export_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("export");
        let stem_dir = export_parent.join(format!("{export_stem}_stems"));

        let mut temp_bounce_files: Vec<PathBuf> = Vec::new();
        // Stems reported done by the engine job; consumed by the stem loop.
        let mut bounced_stems: Vec<OfflineBounceStem> = Vec::new();
        let is_post_fader = matches!(render_mode, ExportRenderMode::StemsPostFader);
        let has_solo = tracks.iter().any(|track| track.soloed);
        let parent_of: HashMap<String, Option<String>> = tracks
            .iter()
            .map(|track| (track.name.clone(), track.parent_track.clone()))
            .collect();
        let soloed_names: HashSet<String> = tracks
            .iter()
            .filter(|track| track.soloed)
            .map(|track| track.name.clone())
            .collect();
        if !matches!(render_mode, ExportRenderMode::Mixdown) {
            // Every selected track is bounced in a single engine pass — the
            // way realtime playback renders all tracks at once — with all
            // conversion (sample rate, bit depth, dither, limiter) applied
            // before samples hit disk. Post-fader keeps faders; pre-fader
            // bypasses them (`apply_fader` below). Folders with a soloed
            // descendant are included too — they sound during playback even
            // when the folder itself is not soloed.
            let tracks_to_bounce: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, track)| {
                    if !selected_tracks.contains(&track.name) || track.muted {
                        return false;
                    }
                    !has_solo
                        || track.soloed
                        || (track.is_folder
                            && Self::folder_has_soloed_descendant(
                                &track.name,
                                &parent_of,
                                &soloed_names,
                            ))
                })
                .map(|(idx, _)| idx)
                .collect();

            if !tracks_to_bounce.is_empty() {
                fs::create_dir_all(&stem_dir).map_err(|e| {
                    io::Error::other(format!(
                        "Failed to create stem directory '{}': {}",
                        stem_dir.display(),
                        e
                    ))
                })?;

                let mut stems: Vec<OfflineBounceStem> = Vec::new();
                for track_idx in &tracks_to_bounce {
                    let track = &tracks[*track_idx];
                    // Render only the export window: the track's content end
                    // (a folder's subtree end) capped at the range end. A
                    // track with no content in the window still gets a
                    // silence stem spanning the range, as before.
                    let content_end = if track.is_folder {
                        Self::folder_content_length(track, &tracks)
                    } else {
                        track
                            .clips
                            .iter()
                            .map(|clip| clip.start.saturating_add(clip.length))
                            .max()
                            .unwrap_or(0)
                    }
                    .min(range_end);
                    let render_length = content_end
                        .saturating_sub(range_start)
                        .max(range_end - range_start)
                        .max(1);
                    let automation_lanes = {
                        let state_guard = state.read().expect("state lock poisoned");
                        if let Some(t) = state_guard.tracks.iter().find(|t| t.name == track.name) {
                            build_offline_automation_lanes(&t.automation_lanes)
                        } else {
                            Vec::new()
                        }
                    };
                    // Normalization needs a separate sweep after the render:
                    // the engine writes one WAV temp at the export rate and
                    // bit depth, which the stem loop below measures, gains
                    // and re-encodes. Without normalization the temps are
                    // already the final files in every selected format.
                    let outputs: Vec<OfflineStemOutput> = if normalize {
                        let temp_path = stem_dir.join(format!(
                            ".maolan_bounce_{}_{}.wav",
                            std::process::id(),
                            Self::sanitize_export_component(&track.name)
                        ));
                        temp_bounce_files.push(temp_path.clone());
                        vec![OfflineStemOutput {
                            path: temp_path.to_string_lossy().to_string(),
                            format: maolan_engine::audio_codec::AudioEncodeFormat::Wav(
                                Self::export_bit_depth_to_wav(bit_depth),
                            ),
                            dither: Self::export_dither_to_engine(dither),
                        }]
                    } else {
                        export_formats
                            .iter()
                            .map(|format| {
                                let temp_path = stem_dir.join(format!(
                                    ".maolan_bounce_{}_{}.{}",
                                    std::process::id(),
                                    Self::sanitize_export_component(&track.name),
                                    Self::export_format_extension(*format)
                                ));
                                temp_bounce_files.push(temp_path.clone());
                                OfflineStemOutput {
                                    path: temp_path.to_string_lossy().to_string(),
                                    format: Self::export_format_to_engine(*format, bit_depth),
                                    dither: Self::export_dither_to_engine(dither),
                                }
                            })
                            .collect()
                    };
                    stems.push(OfflineBounceStem {
                        track_name: track.name.clone(),
                        start_sample: range_start,
                        length_samples: render_length,
                        sample_rate: sample_rate.max(1) as u32,
                        limiter_ceiling: if master_limiter && !normalize {
                            Some(master_limiter_ceiling_dbtp)
                        } else {
                            None
                        },
                        automation_lanes,
                        apply_fader: is_post_fader,
                        outputs,
                    });
                }

                progress_callback(0.05, Some("Bouncing tracks...".to_string()));
                tokio::task::yield_now().await;
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(io::Error::other("Export cancelled".to_string()));
                }
                if let Err(e) = CLIENT
                    .send(EngineMessage::Request(Action::StemsOfflineBounce {
                        stems,
                        mixdown_hw_out_ports: None,
                    }))
                    .await
                {
                    return Err(io::Error::other(format!(
                        "Failed to request stems bounce: {e}"
                    )));
                }

                if let Some(notify) = bounce_notify {
                    let finished = loop {
                        notify.notified().await;
                        let outcome = options
                            .stem_bounce_outcome
                            .lock()
                            .expect("stem bounce outcome lock poisoned");
                        match &*outcome {
                            StemBounceOutcome::Pending => continue,
                            StemBounceOutcome::Canceled => {
                                return Err(io::Error::other("Export cancelled".to_string()));
                            }
                            StemBounceOutcome::Failed(e) => {
                                return Err(io::Error::other(format!("Stem render failed: {e}")));
                            }
                            StemBounceOutcome::Done(stems) => break stems.clone(),
                        }
                    };
                    bounced_stems.extend(finished);
                    progress_callback(0.20, Some("Bounces complete".to_string()));
                    tokio::task::yield_now().await;
                }
            }
        }

        if !matches!(render_mode, ExportRenderMode::Mixdown) && selected_tracks.is_empty() {
            return Err(io::Error::other(
                "Stem export requires at least one selected track",
            ));
        }
        progress_callback(0.1, Some("Loading and mixing tracks".to_string()));
        tokio::task::yield_now().await;
        if matches!(render_mode, ExportRenderMode::Mixdown) {
            let output_ports = if selected_hw_out_ports.is_empty() {
                let mut routed_ports: Vec<usize> = connections
                    .iter()
                    .filter(|conn| conn.kind == Kind::Audio && conn.to_track == "hw:out")
                    .map(|conn| conn.to_port)
                    .collect();
                routed_ports.sort_unstable();
                routed_ports.dedup();
                routed_ports
            } else {
                selected_hw_out_ports
            };
            if output_ports.is_empty() {
                return Err(io::Error::other(
                    "Mixdown export requires at least one selected hw:out port",
                ));
            }
            let output_channels = output_ports.len();
            let normalize_params = ExportNormalizeParams {
                mode: normalize_mode,
                target_dbfs: normalize_target_dbfs,
                target_lufs: normalize_target_lufs,
                true_peak_dbtp: normalize_true_peak_dbtp,
                tp_limiter: normalize_tp_limiter,
                sample_rate,
                output_channels,
            };
            let hw_out_channel_map: HashMap<usize, usize> = output_ports
                .iter()
                .enumerate()
                .map(|(channel_idx, port)| (*port, channel_idx))
                .collect();
            let track_map: HashMap<String, ExportTrackData> =
                tracks.iter().map(|t| (t.name.clone(), t.clone())).collect();
            let mut mixed_buffer = vec![0.0_f32; total_length * output_channels];
            for (track_idx, track) in tracks.iter().enumerate() {
                if track.muted || (has_solo && !track.soloed) {
                    continue;
                }
                let track_progress_start = 0.1 + (track_idx as f32 / tracks.len() as f32) * 0.7;
                let track_progress_span = 0.7 / tracks.len() as f32;
                progress_callback(
                    track_progress_start,
                    Some(format!("Processing track: {}", track.name)),
                );
                tokio::task::yield_now().await;
                let mut routed_ports: Vec<(usize, usize)> = Vec::new();
                for source_port in 0..track.output_ports {
                    let mut visited = HashSet::new();
                    for hw_out_port in Self::reachable_hw_out_ports(
                        &track.name,
                        source_port,
                        &connections,
                        &track_map,
                        &mut visited,
                    ) {
                        if let Some(&dest_channel) = hw_out_channel_map.get(&hw_out_port) {
                            routed_ports.push((source_port, dest_channel));
                        }
                    }
                }
                routed_ports.sort_unstable();
                routed_ports.dedup();
                if routed_ports.is_empty() {
                    continue;
                }
                let track_buffer = Self::mix_track_clips_to_channels(
                    &track.clips,
                    session_root,
                    total_length,
                    track.output_ports,
                    track.level,
                    track.balance,
                    true,
                )?;
                let valid_ports: Vec<(usize, usize)> = routed_ports
                    .into_iter()
                    .filter(|(s, _)| *s < track.output_ports)
                    .collect();
                let is_identity = output_channels == track.output_ports
                    && valid_ports.len() == output_channels
                    && valid_ports.iter().all(|(s, d)| s == d)
                    && valid_ports.iter().map(|(s, _)| *s).max()
                        == Some(output_channels.saturating_sub(1));
                if is_identity {
                    maolan_engine::simd::add_inplace(&mut mixed_buffer, &track_buffer);
                } else if valid_ports.len() == 1 {
                    let (source_port, dest_channel) = valid_ports[0];
                    let mut mixed_idx = dest_channel;
                    let mut track_idx = source_port;
                    for _ in 0..total_length {
                        mixed_buffer[mixed_idx] += track_buffer[track_idx];
                        mixed_idx += output_channels;
                        track_idx += track.output_ports;
                    }
                } else {
                    let is_stereo_swap = output_channels == 2
                        && track.output_ports == 2
                        && valid_ports.len() == 2
                        && valid_ports[0] == (0, 1)
                        && valid_ports[1] == (1, 0);
                    if is_stereo_swap {
                        // Hand-rolled SSE rather than `fearless_simd`: the
                        // adjacent-pair lane shuffle (`0xB1`) has no portable
                        // equivalent in fearless_simd 1.x, and expressing it
                        // through deinterleave/interleave would need scratch
                        // buffers in this accumulation hot path.
                        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
                        unsafe {
                            #[cfg(target_arch = "x86")]
                            use std::arch::x86::*;
                            #[cfg(target_arch = "x86_64")]
                            use std::arch::x86_64::*;
                            let mut frame = 0;
                            let end = total_length.saturating_sub(3);
                            while frame < end {
                                let t1 = _mm_loadu_ps(track_buffer.as_ptr().add(frame * 2));
                                let t2 = _mm_loadu_ps(track_buffer.as_ptr().add(frame * 2 + 4));
                                let shuffled1 = _mm_shuffle_ps(t1, t1, 0xB1);
                                let shuffled2 = _mm_shuffle_ps(t2, t2, 0xB1);
                                let m1 = _mm_loadu_ps(mixed_buffer.as_ptr().add(frame * 2));
                                let m2 = _mm_loadu_ps(mixed_buffer.as_ptr().add(frame * 2 + 4));
                                _mm_storeu_ps(
                                    mixed_buffer.as_mut_ptr().add(frame * 2),
                                    _mm_add_ps(m1, shuffled1),
                                );
                                _mm_storeu_ps(
                                    mixed_buffer.as_mut_ptr().add(frame * 2 + 4),
                                    _mm_add_ps(m2, shuffled2),
                                );
                                frame += 4;
                            }
                            for frame in frame..total_length {
                                let track_base = frame * 2;
                                let mixed_base = frame * 2;
                                mixed_buffer[mixed_base + 1] += track_buffer[track_base];
                                mixed_buffer[mixed_base] += track_buffer[track_base + 1];
                            }
                        }
                        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
                        {
                            for frame in 0..total_length {
                                let track_base = frame * 2;
                                let mixed_base = frame * 2;
                                mixed_buffer[mixed_base + 1] += track_buffer[track_base];
                                mixed_buffer[mixed_base] += track_buffer[track_base + 1];
                            }
                        }
                    } else {
                        for (source_port, dest_channel) in &valid_ports {
                            let mut mixed_idx = *dest_channel;
                            let mut track_idx = *source_port;
                            for _ in 0..total_length {
                                mixed_buffer[mixed_idx] += track_buffer[track_idx];
                                mixed_idx += output_channels;
                                track_idx += track.output_ports;
                            }
                        }
                    }
                }
                progress_callback(
                    track_progress_start + track_progress_span,
                    Some(format!("Finished: {}", track.name)),
                );
                tokio::task::yield_now().await;
            }
            mixed_buffer =
                Self::crop_export_range(&mixed_buffer, range_start, range_end, output_channels);
            if realtime_fallback {
                progress_callback(0.82, Some("Real-time fallback pacing".to_string()));
                let seconds = (total_length as f64 / sample_rate.max(1) as f64).max(0.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
            }

            if normalize {
                Self::apply_export_normalization(&mut mixed_buffer, normalize_params)?;
            }
            if master_limiter {
                let ceiling_amp = 10.0_f32
                    .powf(master_limiter_ceiling_dbtp / 20.0)
                    .clamp(0.0, 1.0);
                maolan_engine::simd::clamp_inplace(&mut mixed_buffer, -ceiling_amp, ceiling_amp);
            }
            let base_path = Self::export_base_path(export_path.to_path_buf());
            let write_span = 0.1 / export_formats.len().max(1) as f32;
            for (format_idx, format) in export_formats.iter().enumerate() {
                let write_progress = 0.9 + write_span * format_idx as f32;
                progress_callback(
                    write_progress.clamp(0.0, 0.99),
                    Some(format!("Writing {} ({bit_depth})", format)),
                );
                tokio::task::yield_now().await;
                let out_path = base_path.with_extension(Self::export_format_extension(*format));
                Self::write_export_audio(ExportWriteRequest {
                    export_path: &out_path,
                    mixed_buffer: &mixed_buffer,
                    sample_rate,
                    output_channels,
                    bit_depth,
                    dither,
                    format: *format,
                })?;
            }
            progress_callback(1.0, Some("Complete".to_string()));

            for path in &temp_bounce_files {
                let _ = fs::remove_file(path);
            }
            return Ok(());
        }

        // A folder with a soloed descendant sounds during playback (the
        // engine's mute/solo policy enables it), so it gets a stem even
        // though the folder itself is not soloed.
        let selected_tracks: Vec<_> = tracks
            .iter()
            .filter(|track| {
                if !selected_tracks.contains(&track.name) || track.muted {
                    return false;
                }
                !has_solo
                    || track.soloed
                    || (track.is_folder
                        && Self::folder_has_soloed_descendant(
                            &track.name,
                            &parent_of,
                            &soloed_names,
                        ))
            })
            .collect();
        if selected_tracks.is_empty() {
            return Err(io::Error::other(
                "No selected tracks are eligible for stem export",
            ));
        }

        for (idx, track) in selected_tracks.iter().enumerate() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(io::Error::other("Export cancelled".to_string()));
            }
            let start = 0.1 + (idx as f32 / selected_tracks.len() as f32) * 0.75;
            progress_callback(start, Some(format!("Rendering stem: {}", track.name)));
            tokio::task::yield_now().await;
            let Some(stem) = bounced_stems
                .iter()
                .find(|stem| stem.track_name == track.name)
            else {
                continue;
            };
            if normalize {
                // Separate sweep: measure and gain the rendered WAV temp
                // (already at the export sample rate and bit depth), apply
                // the master limiter, and encode the final format(s).
                let temp_path = PathBuf::from(&stem.outputs[0].path);
                let (mut samples, channels, decoded_rate) =
                    decode_audio_to_f32_interleaved_sync(&temp_path).map_err(|e| {
                        io::Error::other(format!(
                            "Failed to decode bounced audio '{}': {}",
                            temp_path.display(),
                            e
                        ))
                    })?;
                Self::apply_export_normalization(
                    &mut samples,
                    ExportNormalizeParams {
                        mode: normalize_mode,
                        target_dbfs: normalize_target_dbfs,
                        target_lufs: normalize_target_lufs,
                        true_peak_dbtp: normalize_true_peak_dbtp,
                        tp_limiter: normalize_tp_limiter,
                        sample_rate: decoded_rate as i32,
                        output_channels: channels,
                    },
                )?;
                if master_limiter {
                    let ceiling_amp = 10.0_f32
                        .powf(master_limiter_ceiling_dbtp / 20.0)
                        .clamp(0.0, 1.0);
                    maolan_engine::simd::clamp_inplace(&mut samples, -ceiling_amp, ceiling_amp);
                }
                for format in &export_formats {
                    let stem_file = stem_dir.join(format!(
                        "{}_{}.{}",
                        Self::sanitize_export_component(&track.name),
                        stem_mode_label,
                        Self::export_format_extension(*format)
                    ));
                    Self::write_export_audio(ExportWriteRequest {
                        export_path: &stem_file,
                        mixed_buffer: &samples,
                        sample_rate: decoded_rate as i32,
                        output_channels: channels,
                        bit_depth,
                        dither,
                        format: *format,
                    })?;
                }
            } else {
                // The engine already converted everything during the render:
                // rename each temp into its final stem name as-is.
                for output in &stem.outputs {
                    let stem_file = stem_dir.join(format!(
                        "{}_{}.{}",
                        Self::sanitize_export_component(&track.name),
                        stem_mode_label,
                        Self::engine_format_extension(output.format)
                    ));
                    fs::rename(&output.path, &stem_file)?;
                }
            }
            if realtime_fallback {
                let seconds = (total_length as f64 / sample_rate.max(1) as f64).max(0.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
            }
        }
        progress_callback(
            1.0,
            Some(format!(
                "Complete (stems written to {})",
                stem_dir.display()
            )),
        );

        for path in &temp_bounce_files {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }
}
