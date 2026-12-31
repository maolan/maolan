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
}
