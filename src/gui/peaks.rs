use super::*;

impl Maolan {
    pub(super) fn audio_clip_key(
        track_name: &str,
        clip_name: &str,
        start: usize,
        length: usize,
        offset: usize,
    ) -> AudioClipKey {
        AudioClipKey {
            track_name: track_name.to_string(),
            clip_name: clip_name.to_string(),
            start,
            length,
            offset,
        }
    }

    pub(super) fn sanitize_peak_file_component(value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for ch in value.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        if out.is_empty() {
            "clip".to_string()
        } else {
            out
        }
    }

    pub(super) fn build_peak_file_rel(
        track_name: &str,
        clip_idx: usize,
        clip_name: &str,
    ) -> String {
        let track = Self::sanitize_peak_file_component(track_name);
        let clip = Self::sanitize_peak_file_component(clip_name);
        format!("peaks/{}_{:04}_{}.json", track, clip_idx, clip)
    }

    pub(super) fn peak_cache_metadata_path(peaks_path: &Path) -> PathBuf {
        let mut path = peaks_path.as_os_str().to_os_string();
        path.push(".meta");
        PathBuf::from(path)
    }

    pub(super) fn peak_cache_source_metadata(
        source_path: &Path,
        clip_name: &str,
    ) -> Option<PeakCacheMetadata> {
        let metadata = fs::metadata(source_path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let modified_ns = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(PeakCacheMetadata {
            algorithm_version: PEAK_CACHE_ALGORITHM_VERSION,
            source: clip_name.to_string(),
            source_size: metadata.len(),
            source_modified_ns: u64::try_from(modified_ns).ok()?,
        })
    }

    pub(super) fn read_peak_cache_metadata(peaks_path: &Path) -> io::Result<PeakCacheMetadata> {
        let file = File::open(Self::peak_cache_metadata_path(peaks_path))?;
        serde_json::from_reader(BufReader::new(file)).map_err(io::Error::other)
    }

    pub(super) fn write_peak_cache_metadata(
        peaks_path: &Path,
        metadata: &PeakCacheMetadata,
    ) -> io::Result<()> {
        let file = File::create(Self::peak_cache_metadata_path(peaks_path))?;
        serde_json::to_writer(BufWriter::new(file), metadata).map_err(io::Error::other)
    }

    pub(super) fn peak_cache_is_fresh(
        source_path: &Path,
        clip_name: &str,
        peaks_path: &Path,
    ) -> bool {
        let Ok(peak_file_metadata) = fs::metadata(peaks_path) else {
            return false;
        };
        if !peak_file_metadata.is_file() || peak_file_metadata.len() == 0 {
            return false;
        }

        let source = Self::peak_cache_source_metadata(source_path, clip_name);
        match Self::read_peak_cache_metadata(peaks_path) {
            Ok(saved) => {
                saved.algorithm_version == PEAK_CACHE_ALGORITHM_VERSION
                    && saved.source == clip_name
                    && source.as_ref().is_none_or(|source| source == &saved)
            }
            Err(err) if err.kind() != io::ErrorKind::NotFound => false,
            Err(_) => {
                if source.is_none() {
                    return true;
                }
                let (Ok(source_modified), Ok(peak_modified)) = (
                    fs::metadata(source_path).and_then(|metadata| metadata.modified()),
                    peak_file_metadata.modified(),
                ) else {
                    return false;
                };
                peak_modified >= source_modified
            }
        }
    }

    /// Decode `path` once via the engine's incremental [`StreamingDecoder`],
    /// accumulating min/max peak bins against `total_frames`. Calls `emit`
    /// with `(bin_start, bin_end, accum, touched)` whenever newly completed
    /// bins are available so callers can stream partial peak chunks. Returns
    /// the final `(accum, touched)` bin buffers.
    pub(super) fn decode_streaming_peak_bins(
        path: &Path,
        total_frames: usize,
        mut emit: impl FnMut(usize, usize, &[Vec<[f32; 2]>], &[Vec<bool>]),
    ) -> std::io::Result<(PeakBins, PeakTouchedBins)> {
        let mut decoder = StreamingDecoder::new(path)?;
        let channels = decoder.channels();
        let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
        let mut accum = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        let mut touched = vec![vec![false; target_bins]; channels];
        let mut processed_frames = 0usize;
        let mut last_emitted_bin = 0usize;

        while let Some(chunk) = decoder.next_chunk(CHUNK_FRAMES)? {
            let frames_read = chunk.len() / channels;
            if frames_read == 0 {
                continue;
            }
            for (frame_offset, frame) in chunk.chunks(channels).enumerate() {
                let frame_index = processed_frames + frame_offset;
                if frame_index >= total_frames {
                    break;
                }
                let bin = ((frame_index * target_bins) / total_frames).min(target_bins - 1);
                for (channel_idx, sample) in frame.iter().enumerate() {
                    let s = sample.clamp(-1.0, 1.0);
                    if !touched[channel_idx][bin] {
                        accum[channel_idx][bin] = [s, s];
                        touched[channel_idx][bin] = true;
                    } else {
                        accum[channel_idx][bin][0] = accum[channel_idx][bin][0].min(s);
                        accum[channel_idx][bin][1] = accum[channel_idx][bin][1].max(s);
                    }
                }
            }
            processed_frames = processed_frames.saturating_add(frames_read);
            let emit_end = (((processed_frames * target_bins) / total_frames) + 1).min(target_bins);
            if emit_end > last_emitted_bin {
                emit(last_emitted_bin, emit_end, &accum, &touched);
                last_emitted_bin = emit_end;
            }
        }
        Ok((accum, touched))
    }

    pub(super) fn compute_audio_clip_peaks(path: &Path) -> std::io::Result<ClipPeaks> {
        // Long files stream through the incremental decoder so the whole
        // file is never held in memory. `probe_audio_file` reports exact
        // frame counts for lossless containers; for formats with approximate
        // durations (e.g. MP3) bin boundaries may shift by a sub-bin amount.
        let probed_frames = probe_audio_file(path).ok().and_then(|info| info.frames);
        if let Some(total_frames) = probed_frames.filter(|frames| *frames > MAX_PEAK_BINS as u64) {
            let (accum, touched) =
                Self::decode_streaming_peak_bins(path, total_frames as usize, |_, _, _, _| {})?;
            if touched.iter().all(|ch| ch.iter().all(|t| !t)) {
                return Ok(Arc::new(Vec::new()));
            }
            let peaks = accum
                .iter()
                .zip(touched.iter())
                .map(|(bins, touched)| {
                    bins.iter()
                        .zip(touched.iter())
                        .map(|(pair, t)| if *t { *pair } else { [0.0_f32, 0.0_f32] })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(peaks));
        }

        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        let mut per_channel = vec![Vec::with_capacity(samples.len() / channels + 1); channels];
        for frame in samples.chunks(channels) {
            for (channel_idx, sample) in frame.iter().enumerate() {
                per_channel[channel_idx].push(sample.clamp(-1.0, 1.0));
            }
        }

        if per_channel.iter().all(|ch| ch.is_empty()) {
            return Ok(Arc::new(Vec::new()));
        }

        let target_bins = per_channel
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .clamp(1024, MAX_PEAK_BINS);

        let mut peaks = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        for channel_idx in 0..channels {
            let samples = &per_channel[channel_idx];
            if samples.is_empty() {
                continue;
            }
            let mut touched = vec![false; target_bins];
            for (i, sample) in samples.iter().enumerate() {
                let bin = (i * target_bins) / samples.len();
                let idx = bin.min(target_bins - 1);
                if !touched[idx] {
                    peaks[channel_idx][idx] = [*sample, *sample];
                    touched[idx] = true;
                } else {
                    peaks[channel_idx][idx][0] = peaks[channel_idx][idx][0].min(*sample);
                    peaks[channel_idx][idx][1] = peaks[channel_idx][idx][1].max(*sample);
                }
            }
        }
        Ok(Arc::new(peaks))
    }

    pub(super) fn read_clip_peaks_file(path: &Path) -> std::io::Result<ClipPeaks> {
        let file = File::open(path)?;
        let json: Value = serde_json::from_reader(BufReader::new(file))?;
        let peaks_val = json.get("peaks").cloned().unwrap_or(Value::Null);
        let Some(root) = peaks_val.as_array() else {
            return Ok(Arc::new(Vec::new()));
        };

        if root.first().is_some_and(Value::is_number) {
            let mono = root
                .iter()
                .filter_map(Value::as_f64)
                .map(|v| {
                    let a = (v as f32).abs().clamp(0.0, 1.0);
                    [-a, a]
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(if mono.is_empty() {
                Vec::new()
            } else {
                vec![mono]
            }));
        }

        let first = root.first();
        if first.is_some_and(|v| {
            v.as_array()
                .is_some_and(|a| a.len() == 2 && a[0].is_number() && a[1].is_number())
        }) {
            let mono = root
                .iter()
                .filter_map(Value::as_array)
                .filter_map(|pair| {
                    let min = pair.first()?.as_f64()? as f32;
                    let max = pair.get(1)?.as_f64()? as f32;
                    Some([min.min(max).clamp(-1.0, 1.0), min.max(max).clamp(-1.0, 1.0)])
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(if mono.is_empty() {
                Vec::new()
            } else {
                vec![mono]
            }));
        }

        let mut per_channel: Vec<Vec<[f32; 2]>> = Vec::with_capacity(root.len());
        for channel in root {
            let Some(arr) = channel.as_array() else {
                continue;
            };
            let mut ch = Vec::with_capacity(arr.len());
            for peak in arr {
                if let Some(pair) = peak.as_array()
                    && pair.len() == 2
                    && let (Some(min), Some(max)) = (
                        pair.first().and_then(Value::as_f64),
                        pair.get(1).and_then(Value::as_f64),
                    )
                {
                    let min = min as f32;
                    let max = max as f32;
                    ch.push([min.min(max).clamp(-1.0, 1.0), min.max(max).clamp(-1.0, 1.0)]);
                    continue;
                }
                if let Some(v) = peak.as_f64() {
                    let a = (v as f32).abs().clamp(0.0, 1.0);
                    ch.push([-a, a]);
                }
            }
            per_channel.push(ch);
        }
        Ok(Arc::new(per_channel))
    }

    pub(super) fn stream_peak_file_to_queue(
        peaks_path: &Path,
        track_name: String,
        clip_name: String,
        start: usize,
        length: usize,
        offset: usize,
    ) -> std::io::Result<()> {
        let peaks = Self::read_clip_peaks_file(peaks_path)?;
        if peaks.is_empty() {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: 0,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let channels = peaks.len();
        let target_bins = peaks.first().map(Vec::len).unwrap_or(0);
        if target_bins == 0 {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let mut bin_start = 0usize;
        while bin_start < target_bins {
            let end = (bin_start + BINS_PER_UPDATE).min(target_bins);
            let mut chunk = vec![Vec::with_capacity(end - bin_start); channels];
            for (channel_idx, chunk_channel) in chunk.iter_mut().enumerate().take(channels) {
                if let Some(channel) = peaks.get(channel_idx) {
                    chunk_channel.extend_from_slice(&channel[bin_start..end]);
                }
            }
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name: track_name.clone(),
                    clip_name: clip_name.clone(),
                    start,
                    length,
                    offset,
                    channels,
                    target_bins,
                    bin_start,
                    peaks: chunk,
                    done: false,
                });
            }
            bin_start = end;
        }

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.push(AudioPeakChunkUpdate {
                track_name,
                clip_name,
                start,
                length,
                offset,
                channels,
                target_bins,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }
        Ok(())
    }

    pub(super) fn stream_audio_clip_peaks_to_queue(
        path: &Path,
        track_name: String,
        clip_name: String,
        start: usize,
        length: usize,
        offset: usize,
    ) -> std::io::Result<()> {
        // Long files stream through the incremental decoder so the whole
        // file is never held in memory (see `compute_audio_clip_peaks`).
        let probed_frames = probe_audio_file(path).ok().and_then(|info| info.frames);
        if let Some(total_frames) = probed_frames.filter(|frames| *frames > MAX_PEAK_BINS as u64) {
            let total_frames = total_frames as usize;
            let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
            let (accum, _touched) = Self::decode_streaming_peak_bins(
                path,
                total_frames,
                |bin_start, bin_end, accum, touched| {
                    let mut peaks_chunk =
                        vec![Vec::with_capacity(bin_end - bin_start); accum.len()];
                    for (channel_idx, chunk_channel) in peaks_chunk.iter_mut().enumerate() {
                        for bin in bin_start..bin_end {
                            let pair = if touched[channel_idx][bin] {
                                accum[channel_idx][bin]
                            } else {
                                [0.0_f32, 0.0_f32]
                            };
                            chunk_channel.push(pair);
                        }
                    }
                    if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                        queue.push(AudioPeakChunkUpdate {
                            track_name: track_name.clone(),
                            clip_name: clip_name.clone(),
                            start,
                            length,
                            offset,
                            channels: accum.len(),
                            target_bins,
                            bin_start,
                            peaks: peaks_chunk,
                            done: false,
                        });
                    }
                },
            )?;
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: accum.len(),
                    target_bins,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        let total_frames = samples.len() / channels.max(1);
        if total_frames == 0 {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
        let mut accum = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        let mut touched = vec![vec![false; target_bins]; channels];
        let mut processed_frames = 0usize;
        let mut last_emitted_bin = 0usize;
        let mut sample_offset = 0usize;

        while processed_frames < total_frames {
            let frames_to_read = (total_frames - processed_frames).min(CHUNK_FRAMES);
            let samples_to_read = frames_to_read.saturating_mul(channels);
            let end = (sample_offset + samples_to_read).min(samples.len());
            let chunk = &samples[sample_offset..end];
            if chunk.is_empty() {
                break;
            }
            let frames_read = chunk.len() / channels.max(1);
            if frames_read == 0 {
                break;
            }
            sample_offset = sample_offset.saturating_add(chunk.len());

            for (frame_offset, frame) in chunk.chunks(channels).enumerate() {
                let frame_index = processed_frames + frame_offset;
                let bin = ((frame_index * target_bins) / total_frames).min(target_bins - 1);
                for (channel_idx, sample) in frame.iter().enumerate() {
                    let s = sample.clamp(-1.0, 1.0);
                    if !touched[channel_idx][bin] {
                        accum[channel_idx][bin] = [s, s];
                        touched[channel_idx][bin] = true;
                    } else {
                        accum[channel_idx][bin][0] = accum[channel_idx][bin][0].min(s);
                        accum[channel_idx][bin][1] = accum[channel_idx][bin][1].max(s);
                    }
                }
            }

            processed_frames = processed_frames.saturating_add(frames_read);
            let emit_end = (((processed_frames * target_bins) / total_frames) + 1).min(target_bins);
            if emit_end > last_emitted_bin {
                let mut peaks_chunk =
                    vec![Vec::with_capacity(emit_end - last_emitted_bin); channels];
                for channel_idx in 0..channels {
                    for bin in last_emitted_bin..emit_end {
                        let pair = if touched[channel_idx][bin] {
                            accum[channel_idx][bin]
                        } else {
                            [0.0_f32, 0.0_f32]
                        };
                        peaks_chunk[channel_idx].push(pair);
                    }
                }
                if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                    queue.push(AudioPeakChunkUpdate {
                        track_name: track_name.clone(),
                        clip_name: clip_name.clone(),
                        start,
                        length,
                        offset,
                        channels,
                        target_bins,
                        bin_start: last_emitted_bin,
                        peaks: peaks_chunk,
                        done: false,
                    });
                }
                last_emitted_bin = emit_end;
            }
        }

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.push(AudioPeakChunkUpdate {
                track_name,
                clip_name,
                start,
                length,
                offset,
                channels,
                target_bins,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }
        Ok(())
    }

    pub(super) fn audio_clip_source_length(path: &Path) -> std::io::Result<usize> {
        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        Ok(samples.len() / channels.max(1))
    }

    #[allow(dead_code)]
    pub(super) fn audio_clip_channel_count(path: &Path) -> std::io::Result<usize> {
        let (_, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        Ok(channels.max(1))
    }
}
