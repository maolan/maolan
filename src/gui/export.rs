use super::*;

impl Maolan {
    pub(super) fn write_export_audio(req: ExportWriteRequest<'_>) -> io::Result<()> {
        let export_path = req.export_path;
        let tmp_path = export_path.with_extension(format!(
            "{}.tmp",
            export_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("export")
        ));
        let format = Self::export_format_to_engine(req.format, req.bit_depth);
        let dither = Self::export_dither_to_engine(req.dither);
        let result = maolan_engine::audio_codec::encode_audio_to_file(
            &tmp_path,
            req.mixed_buffer,
            req.output_channels.max(1),
            req.sample_rate as u32,
            format,
            dither,
        );
        if result.is_ok() {
            fs::rename(&tmp_path, export_path)?;
        }
        result
    }

    pub(super) fn export_format_to_engine(
        format: ExportFormat,
        bit_depth: ExportBitDepth,
    ) -> AudioEncodeFormat {
        match format {
            ExportFormat::Wav => AudioEncodeFormat::Wav(Self::export_bit_depth_to_wav(bit_depth)),
            ExportFormat::Flac => {
                AudioEncodeFormat::Flac(Self::export_bit_depth_to_flac_bits(bit_depth))
            }
            ExportFormat::Ogg => {
                AudioEncodeFormat::OggFlac(Self::export_bit_depth_to_flac_bits(bit_depth))
            }
            ExportFormat::Mp3 => AudioEncodeFormat::Mp3,
        }
    }

    pub(super) fn export_bit_depth_to_wav(bit_depth: ExportBitDepth) -> WavBitDepth {
        match bit_depth {
            ExportBitDepth::Int16 => WavBitDepth::Int16,
            ExportBitDepth::Int24 => WavBitDepth::Int24,
            ExportBitDepth::Int32 => WavBitDepth::Int32,
            ExportBitDepth::Float32 => WavBitDepth::Float32,
        }
    }

    pub(super) fn export_bit_depth_to_flac_bits(bit_depth: ExportBitDepth) -> u16 {
        match bit_depth {
            ExportBitDepth::Int16 => 16,
            ExportBitDepth::Int24 => 24,
            ExportBitDepth::Int32 => 32,
            ExportBitDepth::Float32 => 24,
        }
    }

    pub(super) fn export_dither_to_engine(dither: ExportDither) -> AudioDither {
        match dither {
            ExportDither::None => AudioDither::None,
            ExportDither::Rectangular => AudioDither::Rectangular,
            ExportDither::Triangular => AudioDither::Triangular,
        }
    }

    pub(super) fn measure_lufs_and_true_peak(
        samples: &[f32],
        channels: usize,
        sample_rate: i32,
    ) -> io::Result<(f32, f32)> {
        let mut meter = EbuR128::new(
            channels as u32,
            sample_rate as u32,
            LoudnessMode::I | LoudnessMode::TRUE_PEAK,
        )
        .map_err(|e| io::Error::other(format!("Failed to initialize loudness meter: {e}")))?;
        meter
            .add_frames_f32(samples)
            .map_err(|e| io::Error::other(format!("Loudness analysis failed: {e}")))?;
        let lufs = meter
            .loudness_global()
            .map_err(|e| io::Error::other(format!("Failed to get integrated loudness: {e}")))?
            as f32;
        if !lufs.is_finite() {
            Err(io::Error::other("Integrated loudness is not finite"))
        } else {
            let mut tp = 0.0_f32;
            for ch in 0..channels as u32 {
                let p = meter
                    .true_peak(ch)
                    .map_err(|e| io::Error::other(format!("Failed to get true peak: {e}")))?
                    as f32;
                tp = tp.max(p);
            }
            Ok((lufs, tp))
        }
    }

    pub(super) fn apply_export_normalization(
        mixed_buffer: &mut [f32],
        params: ExportNormalizeParams,
    ) -> io::Result<()> {
        match params.mode {
            ExportNormalizeMode::Peak => {
                let peak = maolan_engine::simd::peak_abs(mixed_buffer);
                if peak > 0.0 {
                    let target_amp = 10.0_f32.powf(params.target_dbfs / 20.0).clamp(0.0, 1.0);
                    let gain = target_amp / peak;
                    maolan_engine::simd::mul_inplace(mixed_buffer, gain);
                }
            }
            ExportNormalizeMode::Loudness => {
                let (measured_lufs, measured_tp_amp) = Self::measure_lufs_and_true_peak(
                    mixed_buffer,
                    params.output_channels,
                    params.sample_rate,
                )?;
                let gain_loudness_db = params.target_lufs - measured_lufs;
                let gain_loudness = 10.0_f32.powf(gain_loudness_db / 20.0);

                let ceiling_amp = 10.0_f32.powf(params.true_peak_dbtp / 20.0).clamp(0.0, 1.0);
                let gain_tp = if measured_tp_amp > 0.0 {
                    ceiling_amp / measured_tp_amp
                } else {
                    gain_loudness
                };

                let applied_gain = if params.tp_limiter {
                    gain_loudness
                } else {
                    gain_loudness.min(gain_tp)
                };

                maolan_engine::simd::mul_inplace(mixed_buffer, applied_gain);

                if params.tp_limiter {
                    let predicted_tp = measured_tp_amp * applied_gain;
                    if predicted_tp > ceiling_amp && ceiling_amp > 0.0 {
                        maolan_engine::simd::clamp_inplace(mixed_buffer, -ceiling_amp, ceiling_amp);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn mix_track_clips_to_channels(
        clips: &[crate::state::AudioClip],
        session_root: &Path,
        total_length: usize,
        output_channels: usize,
        level_db: f32,
        balance: f32,
        apply_fader: bool,
    ) -> io::Result<Vec<f32>> {
        let output_channels = output_channels.max(1);
        let mut mixed = vec![0.0_f32; total_length * output_channels];
        let channel_gains = if apply_fader {
            let level_amp = 10.0_f32.powf(level_db / 20.0);
            if output_channels == 2 {
                vec![
                    if balance <= 0.0 {
                        level_amp
                    } else {
                        level_amp * (1.0 - balance)
                    },
                    if balance >= 0.0 {
                        level_amp
                    } else {
                        level_amp * (1.0 + balance)
                    },
                ]
            } else {
                vec![level_amp; output_channels]
            }
        } else {
            vec![1.0; output_channels]
        };

        for clip in clips {
            let clip_path = if std::path::PathBuf::from(&clip.name).is_absolute() {
                std::path::PathBuf::from(&clip.name)
            } else {
                session_root.join(&clip.name)
            };
            let (samples, clip_channels, _) = decode_audio_to_f32_interleaved_sync(&clip_path)
                .map_err(|e| {
                    io::Error::other(format!(
                        "Failed to decode audio '{}': {}",
                        clip_path.display(),
                        e
                    ))
                })?;
            if samples.is_empty() {
                continue;
            }
            let clip_frames = samples.len() / clip_channels;
            let start_frame = clip.start;
            let offset_frame = clip.offset;
            let length_frames = clip.length.min(clip_frames.saturating_sub(offset_frame));

            for frame_idx in 0..length_frames {
                let src_frame = offset_frame + frame_idx;
                let dst_frame = start_frame + frame_idx;
                if dst_frame >= total_length {
                    break;
                }
                let src_idx = src_frame * clip_channels;
                if src_idx + clip_channels > samples.len() {
                    break;
                }
                let dst_idx = dst_frame * output_channels;
                for out_ch in 0..output_channels {
                    let source_sample = if clip_channels == 1 {
                        samples[src_idx]
                    } else {
                        let source_ch = out_ch.min(clip_channels.saturating_sub(1));
                        samples[src_idx + source_ch]
                    };
                    mixed[dst_idx + out_ch] += source_sample * channel_gains[out_ch];
                }
            }
        }

        Ok(mixed)
    }

    pub(super) fn crop_export_range(
        buffer: &[f32],
        source_start: usize,
        source_end: usize,
        output_channels: usize,
    ) -> Vec<f32> {
        let output_channels = output_channels.max(1);
        let length = source_end.saturating_sub(source_start);
        let mut cropped = vec![0.0; length * output_channels];
        let source_frames = buffer.len() / output_channels;
        let copy_start = source_start.min(source_frames);
        let copy_end = source_end.min(source_frames);
        if copy_end > copy_start {
            let copy_frames = copy_end - copy_start;
            let source_offset = copy_start * output_channels;
            let destination_offset = (copy_start - source_start) * output_channels;
            cropped[destination_offset..destination_offset + copy_frames * output_channels]
                .copy_from_slice(
                    &buffer[source_offset..source_offset + copy_frames * output_channels],
                );
        }
        cropped
    }

    /// Whether `folder_name` has a soloed track anywhere in its subtree,
    /// walking parent chains. Mirrors the engine's `folder_has_soloed_descendant`
    /// (topology.rs) so stem export produces folder stems exactly for the
    /// folders that sound during playback.
    pub(super) fn folder_has_soloed_descendant(
        folder_name: &str,
        parent_of: &HashMap<String, Option<String>>,
        soloed_names: &HashSet<String>,
    ) -> bool {
        soloed_names.iter().any(|soloed| {
            let mut current = parent_of.get(soloed).and_then(|parent| parent.as_deref());
            while let Some(parent) = current {
                if parent == folder_name {
                    return true;
                }
                current = parent_of.get(parent).and_then(|p| p.as_deref());
            }
            false
        })
    }

    /// Map an export render progress (0..1) to the playhead so the GUI
    /// shows where the export currently is. Stems render the range linearly
    /// (the engine pass is sample-ordered); mixdown maps the track-mixing
    /// phase (0.1..0.8 of the overall progress) onto the range.
    /// Only reported progress moves the playhead: offline rendering can run
    /// faster or slower than playback, or stall while encoding.
    pub(super) fn update_export_playhead(&mut self, progress: f32) {
        let Some((start, end)) = self.transfer.export_playhead_range else {
            return;
        };
        // The engine is suspended during the offline render; any leftover
        // playing/paused state would fight the export-driven position.
        self.transport.playing = false;
        self.transport.paused = false;
        self.transport.last_playback_tick = None;
        self.transport.pending_transport_position = None;
        let span = (end - start) as f64;
        let phase = if matches!(
            self.transfer.export_render_mode,
            crate::message::ExportRenderMode::Mixdown
        ) {
            // The mixdown mixes every track across the full range, so only
            // its track-mixing phase maps to a position.
            ((f64::from(progress) - 0.1) / 0.7).clamp(0.0, 1.0)
        } else {
            f64::from(progress).clamp(0.0, 1.0)
        };
        let sample = (start as f64 + phase * span).min(end as f64);
        self.transport.transport_samples = sample;
    }

    /// Whether the export playhead currently drives `transport_samples`.
    pub(super) fn export_playhead_active(&self) -> bool {
        self.transfer.export_playhead_range.is_some()
    }

    /// Stop driving the playhead from export progress and restore the
    /// transport position the user had before the export started.
    pub(super) fn finish_export_playhead(&mut self) {
        self.transfer.export_playhead_range = None;
        if let Some(resume) = self.transfer.export_resume_sample.take() {
            self.transport.transport_samples = resume;
        }
    }

    /// Latest clip end across the session, the export's "All" range end.
    pub(super) fn session_content_end_sample(&self) -> usize {
        self.state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .flat_map(|track| track.audio.clips.iter())
            .map(|clip| clip.start.saturating_add(clip.length))
            .max()
            .unwrap_or(0)
    }

    /// Latest clip end across a folder's own clips and all of its
    /// descendants' clips. Folder tracks hold no clips themselves, so a
    /// folder bounce sized from its own clips alone would collapse to a
    /// single silent frame.
    pub(super) fn folder_content_length(
        folder: &ExportTrackData,
        tracks: &[ExportTrackData],
    ) -> usize {
        let mut children_map: HashMap<String, Vec<String>> = HashMap::new();
        for track in tracks {
            if let Some(parent) = track.parent_track.as_deref() {
                children_map
                    .entry(parent.to_string())
                    .or_default()
                    .push(track.name.clone());
            }
        }
        let clip_end = |clips: &[crate::state::AudioClip]| {
            clips
                .iter()
                .map(|clip| clip.start.saturating_add(clip.length))
                .max()
                .unwrap_or(0)
        };
        let mut max_end = clip_end(&folder.clips);
        let mut visited = HashSet::new();
        let mut stack: Vec<&str> = vec![folder.name.as_str()];
        while let Some(name) = stack.pop() {
            let Some(children) = children_map.get(name) else {
                continue;
            };
            for child in children {
                if !visited.insert(child.clone()) {
                    continue;
                }
                if let Some(track) = tracks.iter().find(|track| track.name == *child) {
                    max_end = max_end.max(clip_end(&track.clips));
                }
                stack.push(child);
            }
        }
        max_end
    }

    /// Read a headerless little-endian f32 stream written by the engine's
    /// single-pass stems bounce.
    /// Compute which hw:out ports a track's output port reaches, following
    /// track-to-track and folder routing. This mirrors the engine's routing
    /// enough to make the offline export sound like the live playback.
    pub(super) fn reachable_hw_out_ports(
        track_name: &str,
        source_port: usize,
        connections: &[crate::state::Connection],
        tracks: &HashMap<String, ExportTrackData>,
        visited: &mut HashSet<(String, usize)>,
    ) -> Vec<usize> {
        if !visited.insert((track_name.to_string(), source_port)) {
            return Vec::new();
        }
        let mut result = Vec::new();
        // Implicit routing: child tracks feed their parent folder's outputs
        // one-to-one when channel counts match. The engine creates these
        // AudioIO connections automatically and does not store them in the
        // session's connection list.
        if let Some(parent_name) = tracks.get(track_name).and_then(|t| t.parent_track.as_ref())
            && let Some(parent) = tracks.get(parent_name)
            && parent.is_folder
            && source_port < parent.output_ports
        {
            result.extend(Self::reachable_hw_out_ports(
                parent_name,
                source_port,
                connections,
                tracks,
                visited,
            ));
        }
        for conn in connections {
            if conn.kind != Kind::Audio {
                continue;
            }
            if conn.from_track != track_name || conn.from_port != source_port {
                continue;
            }
            if conn.to_track == "hw:out" {
                result.push(conn.to_port);
                continue;
            }
            let Some(dest) = tracks.get(&conn.to_track) else {
                continue;
            };
            let is_child_to_folder = dest.is_folder
                && dest
                    .parent_track
                    .as_ref()
                    .is_some_and(|parent| parent == track_name);
            if dest.is_folder {
                if is_child_to_folder {
                    // child track -> folder output: continue from that folder output.
                    result.extend(Self::reachable_hw_out_ports(
                        &conn.to_track,
                        conn.to_port,
                        connections,
                        tracks,
                        visited,
                    ));
                } else {
                    // external source -> folder input: folder sums inputs to all outputs.
                    for out_port in 0..dest.output_ports {
                        result.extend(Self::reachable_hw_out_ports(
                            &conn.to_track,
                            out_port,
                            connections,
                            tracks,
                            visited,
                        ));
                    }
                }
            } else {
                // Normal track: input port routes to the same output port.
                let out_port = conn.to_port.min(dest.output_ports.saturating_sub(1));
                result.extend(Self::reachable_hw_out_ports(
                    &conn.to_track,
                    out_port,
                    connections,
                    tracks,
                    visited,
                ));
            }
        }
        result.sort_unstable();
        result.dedup();
        result
    }
}
