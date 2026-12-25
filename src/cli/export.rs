use crate::cli::support::{ExportSessionData, ExportTrack};
use maolan_engine::{
    audio_codec::{AudioDither, AudioEncodeFormat, WavBitDepth},
    kind::Kind,
    message::AudioClipData,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt, fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use ebur128::{EbuR128, Mode as LoudnessMode};
#[cfg(test)]
use fearless_simd::{Level, dispatch, prelude::*};
#[cfg(test)]
use fearless_simd_macros::simd;

pub const STANDARD_EXPORT_SAMPLE_RATES: [u32; 12] = [
    8000, 11025, 16000, 22050, 32000, 44100, 48000, 88200, 96000, 176400, 192000, 384000,
];

#[cfg(test)]
#[simd]
fn quantize_samples_kernel<S: Simd>(
    simd: S,
    mixed_buffer: &[f32],
    scale: f32,
    min: f32,
    max: f32,
) -> Vec<i32> {
    let lower = S::f32s::splat(simd, -1.0);
    let upper = S::f32s::splat(simd, 1.0);
    let vmin = S::f32s::splat(simd, min);
    let vmax = S::f32s::splat(simd, max);
    let mut quantized = vec![0; mixed_buffer.len()];
    let src_lane_count = S::f32s::LEN;
    let dst_lane_count = S::i32s::LEN;
    let mut src_chunks = mixed_buffer.chunks_exact(src_lane_count);
    let mut dst_chunks = quantized.chunks_exact_mut(dst_lane_count);
    for (src, dst) in src_chunks.by_ref().zip(dst_chunks.by_ref()) {
        let samples = S::f32s::from_slice(simd, src);
        let scaled = samples.min(upper).max(lower) * scale;
        let ints: S::i32s = scaled.round().min(vmax).max(vmin).to_int_precise();
        ints.store_slice(dst);
    }
    for (&sample, quantized) in src_chunks
        .remainder()
        .iter()
        .zip(dst_chunks.into_remainder())
    {
        *quantized = (sample.clamp(-1.0, 1.0) * scale).round().clamp(min, max) as i32;
    }
    quantized
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Wav,
    Flac,
    Mp3,
    Ogg,
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wav => write!(f, "WAV"),
            Self::Flac => write!(f, "FLAC"),
            Self::Mp3 => write!(f, "MP3"),
            Self::Ogg => write!(f, "OGG"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportNormalizeMode {
    Peak,
    Loudness,
}

impl fmt::Display for ExportNormalizeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Peak => write!(f, "Peak"),
            Self::Loudness => write!(f, "Loudness"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRenderMode {
    Mixdown,
    StemsPostFader,
    StemsPreFader,
}

impl fmt::Display for ExportRenderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mixdown => write!(f, "Mixdown"),
            Self::StemsPostFader => write!(f, "Stems (Post-Fader)"),
            Self::StemsPreFader => write!(f, "Stems (Pre-Fader)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportBitDepth {
    Int16,
    Int24,
    Int32,
    Float32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportDither {
    None,
    Rectangular,
    Triangular,
}

impl fmt::Display for ExportBitDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Int16 => write!(f, "16-bit PCM"),
            Self::Int24 => write!(f, "24-bit PCM"),
            Self::Int32 => write!(f, "32-bit PCM"),
            Self::Float32 => write!(f, "32-bit float"),
        }
    }
}

impl fmt::Display for ExportDither {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::None => write!(f, "None"),
            Self::Rectangular => write!(f, "Rectangular"),
            Self::Triangular => write!(f, "Triangular"),
        }
    }
}

pub const EXPORT_RENDER_MODE_ALL: [ExportRenderMode; 3] = [
    ExportRenderMode::Mixdown,
    ExportRenderMode::StemsPostFader,
    ExportRenderMode::StemsPreFader,
];
pub const EXPORT_BIT_DEPTH_ALL: [ExportBitDepth; 4] = [
    ExportBitDepth::Int16,
    ExportBitDepth::Int24,
    ExportBitDepth::Int32,
    ExportBitDepth::Float32,
];
pub const EXPORT_DITHER_ALL: [ExportDither; 3] = [
    ExportDither::None,
    ExportDither::Rectangular,
    ExportDither::Triangular,
];
pub const EXPORT_NORMALIZE_MODE_ALL: [ExportNormalizeMode; 2] =
    [ExportNormalizeMode::Peak, ExportNormalizeMode::Loudness];

#[derive(Debug, Clone)]
pub struct ExportSettings {
    pub sample_rate_hz: u32,
    pub format_wav: bool,
    pub format_flac: bool,
    pub format_mp3: bool,
    pub format_ogg: bool,
    pub bit_depth: ExportBitDepth,
    pub dither: ExportDither,
    pub render_mode: ExportRenderMode,
    pub hw_out_ports: BTreeSet<usize>,
    pub realtime_fallback: bool,
    pub normalize: bool,
    pub normalize_mode: ExportNormalizeMode,
    pub normalize_dbfs: f32,
    pub normalize_lufs: f32,
    pub normalize_dbtp: f32,
    pub normalize_tp_limiter: bool,
    pub master_limiter: bool,
    pub master_limiter_ceiling_dbtp: f32,
}

impl ExportSettings {
    pub fn new(default_sample_rate_hz: u32, hw_output_channels: usize) -> Self {
        Self {
            sample_rate_hz: default_sample_rate_hz,
            format_wav: true,
            format_flac: false,
            format_mp3: false,
            format_ogg: false,
            bit_depth: ExportBitDepth::Int24,
            dither: ExportDither::Triangular,
            render_mode: ExportRenderMode::Mixdown,
            hw_out_ports: default_hw_out_ports(hw_output_channels),
            realtime_fallback: false,
            normalize: false,
            normalize_mode: ExportNormalizeMode::Peak,
            normalize_dbfs: 0.0,
            normalize_lufs: -23.0,
            normalize_dbtp: -1.0,
            normalize_tp_limiter: true,
            master_limiter: true,
            master_limiter_ceiling_dbtp: -1.0,
        }
    }

    pub fn selected_formats(&self) -> Vec<ExportFormat> {
        let mut formats = Vec::new();
        if self.format_wav {
            formats.push(ExportFormat::Wav);
        }
        if self.format_flac {
            formats.push(ExportFormat::Flac);
        }
        if self.format_mp3 {
            formats.push(ExportFormat::Mp3);
        }
        if self.format_ogg {
            formats.push(ExportFormat::Ogg);
        }
        formats
    }

    pub fn normalize_hw_out_ports(&mut self, hw_output_channels: usize) {
        let available: BTreeSet<usize> = (0..hw_output_channels).collect();
        self.hw_out_ports.retain(|port| available.contains(port));
        if self.hw_out_ports.is_empty() {
            self.hw_out_ports = default_hw_out_ports(hw_output_channels);
        }
    }
}

fn default_hw_out_ports(hw_output_channels: usize) -> BTreeSet<usize> {
    (0..hw_output_channels).take(2).collect()
}

pub fn export_bit_depth_options(_formats: &[ExportFormat]) -> Vec<ExportBitDepth> {
    EXPORT_BIT_DEPTH_ALL.to_vec()
}

pub fn validate_export_settings(
    settings: &ExportSettings,
    session: &ExportSessionData,
) -> Result<(), String> {
    if settings.selected_formats().is_empty() {
        return Err("Select at least one export format".to_string());
    }
    if matches!(settings.render_mode, ExportRenderMode::Mixdown) && settings.hw_out_ports.is_empty()
    {
        return Err("Select at least one hw:out port for mixdown export".to_string());
    }
    if !(-20.0..=0.0).contains(&settings.master_limiter_ceiling_dbtp) {
        return Err("Master limiter ceiling must be between -20.0 and 0.0 dBTP".to_string());
    }
    if settings.normalize {
        match settings.normalize_mode {
            ExportNormalizeMode::Peak => {
                if !(-60.0..=0.0).contains(&settings.normalize_dbfs) {
                    return Err("Normalize target must be between -60.0 and 0.0 dBFS".to_string());
                }
            }
            ExportNormalizeMode::Loudness => {
                if !(-70.0..=-5.0).contains(&settings.normalize_lufs) {
                    return Err("LUFS target must be between -70.0 and -5.0".to_string());
                }
                if !(-20.0..=0.0).contains(&settings.normalize_dbtp) {
                    return Err("dBTP ceiling must be between -20.0 and 0.0".to_string());
                }
            }
        }
    }
    if session.tracks.is_empty() {
        return Err("No tracks found. Nothing to export.".to_string());
    }
    Ok(())
}

pub fn default_export_base_path(session_dir: &Path) -> PathBuf {
    session_dir.join("export")
}

/// Compute which hw:out ports a track's output port reaches, following
/// track-to-track and folder routing. This mirrors the engine's routing
/// enough to make the offline export sound like the live playback.
fn reachable_hw_out_ports(
    track_name: &str,
    source_port: usize,
    connections: &[crate::cli::support::ExportConnection],
    tracks: &HashMap<String, ExportTrack>,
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
        result.extend(reachable_hw_out_ports(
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
                result.extend(reachable_hw_out_ports(
                    &conn.to_track,
                    conn.to_port,
                    connections,
                    tracks,
                    visited,
                ));
            } else {
                // external source -> folder input: folder sums inputs to all outputs.
                for out_port in 0..dest.output_ports {
                    result.extend(reachable_hw_out_ports(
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
            result.extend(reachable_hw_out_ports(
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

pub async fn export_session<F>(
    session: &ExportSessionData,
    session_root: &Path,
    export_base_path: &Path,
    settings: &ExportSettings,
    mut progress_callback: F,
) -> io::Result<Vec<PathBuf>>
where
    F: FnMut(f32, Option<String>),
{
    let mut tracks = session.tracks.clone();
    let connections = session.connections.clone();
    let total_length = tracks
        .iter()
        .flat_map(|track| track.audio_clips.iter())
        .map(audio_clip_end)
        .max()
        .unwrap_or(0);
    if total_length == 0 {
        return Err(io::Error::other("No audio clips found. Nothing to export."));
    }

    let export_formats = settings.selected_formats();
    let has_solo = tracks.iter().any(|track| track.soloed);

    progress_callback(0.0, Some("Analyzing tracks".to_string()));
    tokio::task::yield_now().await;

    if matches!(settings.render_mode, ExportRenderMode::Mixdown) {
        let output_ports: Vec<usize> = settings.hw_out_ports.iter().copied().collect();
        let output_channels = output_ports.len().max(1);
        let hw_out_channel_map: HashMap<usize, usize> = output_ports
            .iter()
            .enumerate()
            .map(|(channel_idx, port)| (*port, channel_idx))
            .collect();
        let track_map: HashMap<String, ExportTrack> =
            tracks.iter().map(|t| (t.name.clone(), t.clone())).collect();
        let mut mixed_buffer = vec![0.0_f32; total_length * output_channels];
        let track_count = tracks.len().max(1);
        for (track_idx, track) in tracks.iter_mut().enumerate() {
            if track.muted || (has_solo && !track.soloed) {
                continue;
            }
            let progress_start = 0.1 + (track_idx as f32 / track_count as f32) * 0.7;
            let progress_span = 0.7 / track_count as f32;
            progress_callback(
                progress_start,
                Some(format!("Processing track: {}", track.name)),
            );
            tokio::task::yield_now().await;

            let mut routed_ports: Vec<(usize, usize)> = Vec::new();
            for source_port in 0..track.output_ports {
                let mut visited = HashSet::new();
                for hw_out_port in reachable_hw_out_ports(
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
            let track_buffer = mix_track_clips_to_channels(
                &track.audio_clips,
                session_root,
                total_length,
                track.output_ports,
                track.level,
                track.balance,
                true,
            )?;
            for frame in 0..total_length {
                let track_base = frame * track.output_ports.max(1);
                let mixed_base = frame * output_channels;
                for (source_port, dest_channel) in &routed_ports {
                    if *source_port >= track.output_ports.max(1) {
                        continue;
                    }
                    mixed_buffer[mixed_base + *dest_channel] +=
                        track_buffer[track_base + *source_port];
                }
            }
            progress_callback(
                progress_start + progress_span,
                Some(format!("Finished: {}", track.name)),
            );
        }

        if settings.realtime_fallback {
            progress_callback(0.82, Some("Real-time fallback pacing".to_string()));
            let seconds = (total_length as f64 / settings.sample_rate_hz.max(1) as f64).max(0.0);
            tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
        }

        if settings.normalize {
            apply_export_normalization(
                &mut mixed_buffer,
                ExportNormalizeParams {
                    mode: settings.normalize_mode,
                    target_dbfs: settings.normalize_dbfs,
                    target_lufs: settings.normalize_lufs,
                    true_peak_dbtp: settings.normalize_dbtp,
                    tp_limiter: settings.normalize_tp_limiter,
                    sample_rate: settings.sample_rate_hz as i32,
                    output_channels,
                },
            )?;
        }
        apply_master_limiter(
            &mut mixed_buffer,
            settings.master_limiter,
            settings.master_limiter_ceiling_dbtp,
        );

        let base_path = export_base_path.to_path_buf();
        let write_span = 0.1 / export_formats.len().max(1) as f32;
        let mut written = Vec::new();
        for (format_idx, format) in export_formats.iter().enumerate() {
            progress_callback(
                (0.9 + write_span * format_idx as f32).clamp(0.0, 0.99),
                Some(format!("Writing {} ({})", format, settings.bit_depth)),
            );
            let out_path = base_path.with_extension(export_format_extension(*format));
            write_export_audio(ExportWriteRequest {
                export_path: &out_path,
                mixed_buffer: &mixed_buffer,
                sample_rate: settings.sample_rate_hz as i32,
                output_channels,
                bit_depth: settings.bit_depth,
                dither: settings.dither,
                format: *format,
            })?;
            written.push(out_path);
        }
        progress_callback(1.0, Some("Complete".to_string()));
        return Ok(written);
    }

    let stem_mode_label = if matches!(settings.render_mode, ExportRenderMode::StemsPreFader) {
        "pre"
    } else {
        "post"
    };
    let export_parent = export_base_path.parent().unwrap_or_else(|| Path::new("."));
    let export_stem = export_base_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("export");
    let stem_dir = export_parent.join(format!("{export_stem}_stems"));
    fs::create_dir_all(&stem_dir)?;

    let selected_tracks: Vec<&ExportTrack> = tracks
        .iter()
        .filter(|track| !track.muted && (!has_solo || track.soloed))
        .collect();
    if selected_tracks.is_empty() {
        return Err(io::Error::other("No tracks are eligible for stem export"));
    }

    let mut written = Vec::new();
    let is_post_fader = matches!(settings.render_mode, ExportRenderMode::StemsPostFader);
    for (idx, track) in selected_tracks.iter().enumerate() {
        progress_callback(
            0.1 + (idx as f32 / selected_tracks.len().max(1) as f32) * 0.75,
            Some(format!("Rendering stem: {}", track.name)),
        );
        let output_channels = track.output_ports.max(1);
        // Folder tracks hold no clips of their own; their stem is the sum of
        // their subtracks, mixed the way they sound during playback.
        let mut stem_buffer = if track.is_folder {
            mix_folder_descendants(
                track,
                &tracks,
                session_root,
                total_length,
                output_channels,
                is_post_fader,
                has_solo,
                false,
            )?
        } else {
            mix_track_clips_to_channels(
                &track.audio_clips,
                session_root,
                total_length,
                output_channels,
                track.level,
                track.balance,
                is_post_fader,
            )?
        };
        if settings.normalize {
            apply_export_normalization(
                &mut stem_buffer,
                ExportNormalizeParams {
                    mode: settings.normalize_mode,
                    target_dbfs: settings.normalize_dbfs,
                    target_lufs: settings.normalize_lufs,
                    true_peak_dbtp: settings.normalize_dbtp,
                    tp_limiter: settings.normalize_tp_limiter,
                    sample_rate: settings.sample_rate_hz as i32,
                    output_channels,
                },
            )?;
        }
        apply_master_limiter(
            &mut stem_buffer,
            settings.master_limiter,
            settings.master_limiter_ceiling_dbtp,
        );
        for format in &export_formats {
            let stem_file = stem_dir.join(format!(
                "{}_{}.{}",
                sanitize_export_component(&track.name),
                stem_mode_label,
                export_format_extension(*format)
            ));
            write_export_audio(ExportWriteRequest {
                export_path: &stem_file,
                mixed_buffer: &stem_buffer,
                sample_rate: settings.sample_rate_hz as i32,
                output_channels,
                bit_depth: settings.bit_depth,
                dither: settings.dither,
                format: *format,
            })?;
            written.push(stem_file);
        }
        if settings.realtime_fallback {
            let seconds = (total_length as f64 / settings.sample_rate_hz.max(1) as f64).max(0.0);
            tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
        }
    }
    progress_callback(1.0, Some("Complete".to_string()));
    Ok(written)
}

fn audio_clip_end(clip: &AudioClipData) -> usize {
    if !clip.grouped_clips.is_empty() {
        clip.grouped_clips
            .iter()
            .map(audio_clip_end)
            .max()
            .unwrap_or(0)
    } else {
        clip.start + clip.length
    }
}

fn mix_track_clips_to_channels(
    clips: &[AudioClipData],
    session_root: &Path,
    total_length: usize,
    output_channels: usize,
    level_db: f32,
    balance: f32,
    apply_fader: bool,
) -> io::Result<Vec<f32>> {
    let output_channels = output_channels.max(1);
    let mut mixed = vec![0.0_f32; total_length * output_channels];
    let channel_gains = channel_gains(output_channels, level_db, balance, apply_fader);
    for clip in clips {
        mix_clip_into_buffer(
            clip,
            session_root,
            &mut mixed,
            total_length,
            output_channels,
            &channel_gains,
        )?;
    }
    Ok(mixed)
}

fn channel_gains(
    output_channels: usize,
    level_db: f32,
    balance: f32,
    apply_fader: bool,
) -> Vec<f32> {
    if !apply_fader {
        return vec![1.0; output_channels.max(1)];
    }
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
        vec![level_amp; output_channels.max(1)]
    }
}

/// Mix a folder track's stem from its subtracks. Each subtrack is rendered
/// into its own output channels (with its fader applied when `apply_fader`
/// is set) and accumulated one-to-one into the folder's channels, mirroring
/// the engine's implicit child-to-parent routing; the folder's own fader is
/// then applied on top, exactly as it is during playback. Nested folders
/// recurse, so every level's fader is honored.
///
/// Audibility mirrors the engine's mute/solo policy: muted tracks (and
/// tracks inside a muted folder) are silent, and when any track is soloed
/// only soloed tracks and tracks inside a soloed folder contribute. The
/// engine additionally keeps "upstream" tracks of a soloed track audible
/// through explicit cross-track connections; that case is not replicated
/// here.
fn mix_folder_descendants(
    folder: &ExportTrack,
    tracks: &[ExportTrack],
    session_root: &Path,
    total_length: usize,
    output_channels: usize,
    apply_fader: bool,
    has_solo: bool,
    solo_ancestor: bool,
) -> io::Result<Vec<f32>> {
    let output_channels = output_channels.max(1);
    let mut mixed = vec![0.0_f32; total_length * output_channels];
    let by_name: HashMap<&str, &ExportTrack> = tracks
        .iter()
        .map(|track| (track.name.as_str(), track))
        .collect();
    let mut children_map: HashMap<&str, Vec<&str>> = HashMap::new();
    for track in tracks {
        if let Some(parent) = track.parent_track.as_deref() {
            children_map
                .entry(parent)
                .or_default()
                .push(track.name.as_str());
        }
    }
    // Stack entries: (track name, inside a soloed folder, inside a muted
    // folder). A folder's solo/mute state applies to its whole subtree.
    let folder_solo = folder.soloed || solo_ancestor;
    let mut visited = HashSet::new();
    let mut stack: Vec<(&str, bool, bool)> = children_map
        .get(folder.name.as_str())
        .into_iter()
        .flatten()
        .map(|&child| (child, folder_solo, folder.muted))
        .collect();
    while let Some((name, solo_ancestor, muted_ancestor)) = stack.pop() {
        if !visited.insert(name) {
            continue;
        }
        let Some(track) = by_name.get(name).copied() else {
            continue;
        };
        let in_muted_folder = muted_ancestor || track.muted;
        let child_solo = solo_ancestor || track.soloed;
        if track.is_folder {
            // Folders hold no clips; recurse so nested subfolders still
            // contribute — e.g. a soloed grandchild under an unsoloed
            // subfolder sounds during playback. The recursion covers the
            // whole subtree, so its children are not pushed on this stack.
            if in_muted_folder {
                continue;
            }
            let sub_buffer = mix_folder_descendants(
                track,
                tracks,
                session_root,
                total_length,
                track.output_ports.max(1),
                apply_fader,
                has_solo,
                child_solo,
            )?;
            accumulate_ports(
                &mut mixed,
                &sub_buffer,
                total_length,
                output_channels,
                track.output_ports.max(1),
            );
        } else {
            if let Some(children) = children_map.get(name) {
                for &child in children {
                    stack.push((child, child_solo, in_muted_folder));
                }
            }
            if in_muted_folder || (has_solo && !track.soloed && !solo_ancestor) {
                continue;
            }
            let track_channels = track.output_ports.max(1);
            let track_buffer = mix_track_clips_to_channels(
                &track.audio_clips,
                session_root,
                total_length,
                track_channels,
                track.level,
                track.balance,
                apply_fader,
            )?;
            accumulate_ports(
                &mut mixed,
                &track_buffer,
                total_length,
                output_channels,
                track_channels,
            );
        }
    }
    if apply_fader {
        let gains = channel_gains(output_channels, folder.level, folder.balance, true);
        for frame in 0..total_length {
            let base = frame * output_channels;
            for (ch, gain) in gains.iter().enumerate() {
                mixed[base + ch] *= gain;
            }
        }
    }
    Ok(mixed)
}

/// Add `src` into `dst` one output port at a time: source port *i* feeds
/// destination port *i* for the ports both buffers have in common.
fn accumulate_ports(
    dst: &mut [f32],
    src: &[f32],
    total_length: usize,
    dst_channels: usize,
    src_channels: usize,
) {
    let common = dst_channels.min(src_channels);
    for frame in 0..total_length {
        let dst_base = frame * dst_channels;
        let src_base = frame * src_channels;
        for ch in 0..common {
            dst[dst_base + ch] += src[src_base + ch];
        }
    }
}

fn mix_clip_into_buffer(
    clip: &AudioClipData,
    session_root: &Path,
    mixed: &mut [f32],
    total_length: usize,
    output_channels: usize,
    channel_gains: &[f32],
) -> io::Result<()> {
    if clip.muted {
        return Ok(());
    }
    if !clip.grouped_clips.is_empty() {
        for child in &clip.grouped_clips {
            mix_clip_into_buffer(
                child,
                session_root,
                mixed,
                total_length,
                output_channels,
                channel_gains,
            )?;
        }
        return Ok(());
    }
    let clip_path = resolve_audio_clip_path(clip, session_root);
    let (samples, clip_channels, _) =
        maolan_engine::audio_codec::decode_audio_to_f32_interleaved_sync(&clip_path)?;
    if samples.is_empty() {
        return Ok(());
    }
    let clip_frames = samples.len() / clip_channels;
    let offset_frame = clip.offset.min(clip_frames);
    let length_frames = clip.length.min(clip_frames.saturating_sub(offset_frame));
    for frame_idx in 0..length_frames {
        let src_frame = offset_frame + frame_idx;
        let dst_frame = clip.start + frame_idx;
        if dst_frame >= total_length {
            break;
        }
        let src_idx = src_frame * clip_channels;
        let dst_idx = dst_frame * output_channels;
        for out_ch in 0..output_channels {
            let source_sample = if clip_channels == 1 {
                samples[src_idx]
            } else {
                samples[src_idx + out_ch.min(clip_channels.saturating_sub(1))]
            };
            mixed[dst_idx + out_ch] += source_sample * channel_gains[out_ch];
        }
    }
    Ok(())
}

fn resolve_audio_clip_path(clip: &AudioClipData, session_root: &Path) -> PathBuf {
    let name = clip
        .preview_name
        .as_ref()
        .or(clip.source_name.as_ref())
        .unwrap_or(&clip.name);
    let path = PathBuf::from(name);
    if path.is_absolute() {
        path
    } else {
        session_root.join(path)
    }
}

fn apply_master_limiter(samples: &mut [f32], enabled: bool, ceiling_dbtp: f32) {
    if !enabled {
        return;
    }
    let ceiling_amp = 10.0_f32.powf(ceiling_dbtp / 20.0).clamp(0.0, 1.0);
    maolan_engine::simd::clamp_inplace(samples, -ceiling_amp, ceiling_amp);
}

fn export_format_extension(format: ExportFormat) -> &'static str {
    match format {
        ExportFormat::Wav => "wav",
        ExportFormat::Flac => "flac",
        ExportFormat::Mp3 => "mp3",
        ExportFormat::Ogg => "ogg",
    }
}

fn sanitize_export_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        "track".to_string()
    } else {
        out
    }
}

struct ExportWriteRequest<'a> {
    export_path: &'a Path,
    mixed_buffer: &'a [f32],
    sample_rate: i32,
    output_channels: usize,
    bit_depth: ExportBitDepth,
    dither: ExportDither,
    format: ExportFormat,
}

#[derive(Clone, Copy)]
struct ExportNormalizeParams {
    mode: ExportNormalizeMode,
    target_dbfs: f32,
    target_lufs: f32,
    true_peak_dbtp: f32,
    tp_limiter: bool,
    sample_rate: i32,
    output_channels: usize,
}

fn write_export_audio(req: ExportWriteRequest<'_>) -> io::Result<()> {
    let export_path = req.export_path;
    let tmp_path = export_path.with_extension(format!(
        "{}.tmp",
        export_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("export")
    ));
    let format = export_format_to_engine(req.format, req.bit_depth);
    let dither = export_dither_to_engine(req.dither);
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

fn export_format_to_engine(format: ExportFormat, bit_depth: ExportBitDepth) -> AudioEncodeFormat {
    match format {
        ExportFormat::Wav => AudioEncodeFormat::Wav(export_bit_depth_to_wav(bit_depth)),
        ExportFormat::Flac => AudioEncodeFormat::Flac(export_bit_depth_to_flac_bits(bit_depth)),
        ExportFormat::Ogg => AudioEncodeFormat::OggFlac(export_bit_depth_to_flac_bits(bit_depth)),
        ExportFormat::Mp3 => AudioEncodeFormat::Mp3,
    }
}

fn export_bit_depth_to_wav(bit_depth: ExportBitDepth) -> WavBitDepth {
    match bit_depth {
        ExportBitDepth::Int16 => WavBitDepth::Int16,
        ExportBitDepth::Int24 => WavBitDepth::Int24,
        ExportBitDepth::Int32 => WavBitDepth::Int32,
        ExportBitDepth::Float32 => WavBitDepth::Float32,
    }
}

fn export_bit_depth_to_flac_bits(bit_depth: ExportBitDepth) -> u16 {
    match bit_depth {
        ExportBitDepth::Int16 => 16,
        ExportBitDepth::Int24 => 24,
        ExportBitDepth::Int32 => 32,
        ExportBitDepth::Float32 => 24,
    }
}

fn export_dither_to_engine(dither: ExportDither) -> AudioDither {
    match dither {
        ExportDither::None => AudioDither::None,
        ExportDither::Rectangular => AudioDither::Rectangular,
        ExportDither::Triangular => AudioDither::Triangular,
    }
}

fn measure_lufs_and_true_peak(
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
        return Err(io::Error::other("Integrated loudness is not finite"));
    }
    let mut tp = 0.0_f32;
    for ch in 0..channels as u32 {
        tp = tp.max(
            meter
                .true_peak(ch)
                .map_err(|e| io::Error::other(format!("Failed to get true peak: {e}")))?
                as f32,
        );
    }
    Ok((lufs, tp))
}

fn apply_export_normalization(
    samples: &mut [f32],
    params: ExportNormalizeParams,
) -> io::Result<()> {
    match params.mode {
        ExportNormalizeMode::Peak => {
            let peak = maolan_engine::simd::peak_abs(samples);
            if peak > 0.0 {
                let target_amp = 10.0_f32.powf(params.target_dbfs / 20.0).clamp(0.0, 1.0);
                let gain = target_amp / peak;
                maolan_engine::simd::mul_inplace(samples, gain);
            }
        }
        ExportNormalizeMode::Loudness => {
            let (measured_lufs, measured_tp_amp) =
                measure_lufs_and_true_peak(samples, params.output_channels, params.sample_rate)?;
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
            maolan_engine::simd::mul_inplace(samples, applied_gain);
            if params.tp_limiter {
                let predicted_tp = measured_tp_amp * applied_gain;
                if predicted_tp > ceiling_amp && ceiling_amp > 0.0 {
                    maolan_engine::simd::clamp_inplace(samples, -ceiling_amp, ceiling_amp);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod folder_stem_tests {
    use super::*;
    use crate::cli::support::ExportSessionData;

    fn folder_stem_session(clip_name: &str) -> ExportSessionData {
        ExportSessionData {
            tracks: vec![
                ExportTrack {
                    name: "folder".to_string(),
                    level: -6.0,
                    balance: 0.0,
                    muted: false,
                    soloed: false,
                    output_ports: 2,
                    is_folder: true,
                    parent_track: None,
                    audio_clips: vec![],
                },
                ExportTrack {
                    name: "child".to_string(),
                    level: 0.0,
                    balance: 0.0,
                    muted: false,
                    soloed: false,
                    output_ports: 2,
                    is_folder: false,
                    parent_track: Some("folder".to_string()),
                    audio_clips: vec![AudioClipData {
                        name: clip_name.to_string(),
                        start: 0,
                        length: 4410,
                        offset: 0,
                        ..Default::default()
                    }],
                },
            ],
            connections: vec![],
        }
    }

    fn stem_settings(render_mode: ExportRenderMode) -> ExportSettings {
        let mut settings = ExportSettings::new(44_100, 2);
        settings.format_flac = false;
        settings.format_mp3 = false;
        settings.format_ogg = false;
        settings.bit_depth = ExportBitDepth::Float32;
        settings.dither = ExportDither::None;
        settings.render_mode = render_mode;
        settings.master_limiter = false;
        settings
    }

    fn nested_folder_session(clip_name: &str) -> ExportSessionData {
        ExportSessionData {
            tracks: vec![
                ExportTrack {
                    name: "folder".to_string(),
                    level: 0.0,
                    balance: 0.0,
                    muted: false,
                    soloed: false,
                    output_ports: 2,
                    is_folder: true,
                    parent_track: None,
                    audio_clips: vec![],
                },
                ExportTrack {
                    name: "sub".to_string(),
                    level: -6.0,
                    balance: 0.0,
                    muted: false,
                    soloed: false,
                    output_ports: 2,
                    is_folder: true,
                    parent_track: Some("folder".to_string()),
                    audio_clips: vec![],
                },
                ExportTrack {
                    name: "child".to_string(),
                    level: 0.0,
                    balance: 0.0,
                    muted: false,
                    soloed: false,
                    output_ports: 2,
                    is_folder: false,
                    parent_track: Some("sub".to_string()),
                    audio_clips: vec![AudioClipData {
                        name: clip_name.to_string(),
                        start: 0,
                        length: 4410,
                        offset: 0,
                        ..Default::default()
                    }],
                },
            ],
            connections: vec![],
        }
    }

    fn write_test_clip(dir: &Path) {
        let clip_path = dir.join("clip.wav");
        let samples = vec![0.5_f32; 4410 * 2];
        maolan_engine::audio_codec::encode_audio_to_file(
            &clip_path,
            &samples,
            2,
            44_100,
            maolan_engine::audio_codec::AudioEncodeFormat::Wav(
                maolan_engine::audio_codec::WavBitDepth::Float32,
            ),
            maolan_engine::audio_codec::AudioDither::None,
        )
        .expect("encode test clip");
    }

    async fn assert_folder_stem(
        dir: &Path,
        session: &ExportSessionData,
        stem_name: &str,
        expected: f32,
    ) {
        let base = dir.join("export");
        export_session(
            session,
            dir,
            &base,
            &stem_settings(stems_mode(stem_name)),
            |_, _| {},
        )
        .await
        .expect("stem export");
        let stem_path = dir.join("export_stems").join(stem_name);
        let (stem_samples, channels, _) =
            maolan_engine::audio_codec::decode_audio_to_f32_interleaved_sync(&stem_path)
                .expect("decode folder stem");
        assert_eq!(channels, 2, "{stem_name} should stay stereo");
        assert!(!stem_samples.is_empty(), "{stem_name} should not be empty");
        for &sample in &stem_samples[..stem_samples.len().min(4410 * 2)] {
            assert!(
                (sample - expected).abs() < 1.0e-4,
                "{stem_name}: sample {sample} != expected {expected}"
            );
        }
    }

    fn stems_mode(stem_name: &str) -> ExportRenderMode {
        if stem_name.ends_with("_post.wav") {
            ExportRenderMode::StemsPostFader
        } else {
            ExportRenderMode::StemsPreFader
        }
    }

    #[tokio::test]
    async fn folder_stem_contains_subtrack_mix() {
        let dir =
            std::env::temp_dir().join(format!("maolan_folder_stem_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test session dir");
        write_test_clip(&dir);

        let session = folder_stem_session("clip.wav");
        let expected = 0.5 * 10.0_f32.powf(-6.0 / 20.0);
        assert_folder_stem(&dir, &session, "folder_post.wav", expected).await;
        assert_folder_stem(&dir, &session, "folder_pre.wav", 0.5).await;

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn nested_folder_stem_applies_each_levels_fader_once() {
        let dir = std::env::temp_dir().join(format!(
            "maolan_nested_folder_stem_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test session dir");
        write_test_clip(&dir);

        let session = nested_folder_session("clip.wav");
        // Only the subfolder's fader sits between the child and the top
        // folder. A regression that walks the child twice (once per folder
        // level) would add an extra un-faded copy and fail this.
        let expected = 0.5 * 10.0_f32.powf(-6.0 / 20.0);
        assert_folder_stem(&dir, &session, "folder_post.wav", expected).await;
        assert_folder_stem(&dir, &session, "folder_pre.wav", 0.5).await;

        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod dither_tests {
    use super::*;

    /// Tiny deterministic PRNG used for export dither tests.
    struct DitherRng {
        state: u64,
    }

    impl DitherRng {
        fn new(seed: u64) -> Self {
            Self { state: seed.max(1) }
        }

        fn next_u64(&mut self) -> u64 {
            // xorshift64* — good enough for uncorrelated audio dither.
            self.state ^= self.state >> 12;
            self.state ^= self.state << 25;
            self.state ^= self.state >> 27;
            self.state.wrapping_mul(0x2545_f491_4f6c_dd1d)
        }

        /// Uniform random value in [-0.5, 0.5).
        fn uniform_half(&mut self) -> f32 {
            let u = self.next_u64() >> 32;
            (u as f32 / 4_294_967_296.0) - 0.5
        }

        /// Triangular-PDF dither in [-1.0, 1.0) quantization steps.
        fn triangular(&mut self) -> f32 {
            self.uniform_half() + self.uniform_half()
        }

        /// Rectangular-PDF dither in [-0.5, 0.5) quantization steps.
        fn rectangular(&mut self) -> f32 {
            self.uniform_half()
        }
    }

    /// Returns true when the selected bit depth is an integer format that benefits from dither.
    fn dither_is_applicable(bit_depth: ExportBitDepth, dither: ExportDither) -> bool {
        !matches!(dither, ExportDither::None) && !matches!(bit_depth, ExportBitDepth::Float32)
    }

    /// Applies dither in the float domain before quantization. The returned value is already
    /// clamped to [-1.0, 1.0] and scaled by `scale`, suitable for `round()`.
    fn quantize_with_dither(
        sample: f32,
        scale: f32,
        rng: &mut DitherRng,
        dither: ExportDither,
    ) -> f32 {
        let d = match dither {
            ExportDither::None => 0.0,
            ExportDither::Rectangular => rng.rectangular(),
            ExportDither::Triangular => rng.triangular(),
        };
        (sample + d / scale).clamp(-1.0, 1.0) * scale
    }

    fn quantize_samples_for_bit_depth(
        mixed_buffer: &[f32],
        bit_depth: ExportBitDepth,
        dither: ExportDither,
    ) -> (Vec<i32>, u8) {
        let (scale, min, max, bits_per_sample) = match bit_depth {
            ExportBitDepth::Int16 => (i16::MAX as f32, i16::MIN as f32, i16::MAX as f32, 16),
            ExportBitDepth::Int24 => (8_388_607.0, -8_388_608.0, 8_388_607.0, 24),
            ExportBitDepth::Int32 => (i32::MAX as f32, i32::MIN as f32, i32::MAX as f32, 32),
            ExportBitDepth::Float32 => (8_388_607.0, -8_388_608.0, 8_388_607.0, 24),
        };

        if dither_is_applicable(bit_depth, dither) {
            let mut rng = DitherRng::new(0x1234_5678_9abc_defe);
            let samples = mixed_buffer
                .iter()
                .map(|s| {
                    quantize_with_dither(s.clamp(-1.0, 1.0), scale, &mut rng, dither)
                        .round()
                        .clamp(min, max) as i32
                })
                .collect();
            return (samples, bits_per_sample);
        }

        let level = if cfg!(miri) {
            Level::fallback()
        } else {
            Level::new()
        };
        let samples = dispatch!(level, simd => quantize_samples_kernel(
            simd,
            mixed_buffer,
            scale,
            min,
            max
        ));
        (samples, bits_per_sample)
    }

    #[test]
    fn quantization_matches_scalar_reference() {
        let buffer = [
            -2.0, -1.0, -0.75, -0.5, -0.25, -0.0001, 0.0, 0.0001, 0.25, 0.5, 0.75, 1.0, 2.0, 0.333,
            -0.333, 0.125, -0.125,
        ];
        for bit_depth in [
            ExportBitDepth::Int16,
            ExportBitDepth::Int24,
            ExportBitDepth::Int32,
            ExportBitDepth::Float32,
        ] {
            let (quantized, _) =
                quantize_samples_for_bit_depth(&buffer, bit_depth, ExportDither::None);
            let (scale, min, max) = match bit_depth {
                ExportBitDepth::Int16 => (i16::MAX as f32, i16::MIN as f32, i16::MAX as f32),
                ExportBitDepth::Int24 => (8_388_607.0, -8_388_608.0, 8_388_607.0),
                ExportBitDepth::Int32 => (i32::MAX as f32, i32::MIN as f32, i32::MAX as f32),
                ExportBitDepth::Float32 => (8_388_607.0, -8_388_608.0, 8_388_607.0),
            };
            let expected: Vec<i32> = buffer
                .iter()
                .map(|sample| (sample.clamp(-1.0, 1.0) * scale).round().clamp(min, max) as i32)
                .collect();
            assert_eq!(quantized, expected, "bit depth: {bit_depth}");
        }
    }

    #[test]
    fn dither_is_applicable_for_integer_formats() {
        assert!(dither_is_applicable(
            ExportBitDepth::Int16,
            ExportDither::Triangular
        ));
        assert!(dither_is_applicable(
            ExportBitDepth::Int24,
            ExportDither::Rectangular
        ));
        assert!(dither_is_applicable(
            ExportBitDepth::Int32,
            ExportDither::Triangular
        ));
    }

    #[test]
    fn dither_is_not_applicable_for_none_or_float() {
        assert!(!dither_is_applicable(
            ExportBitDepth::Int16,
            ExportDither::None
        ));
        assert!(!dither_is_applicable(
            ExportBitDepth::Float32,
            ExportDither::Triangular
        ));
        assert!(!dither_is_applicable(
            ExportBitDepth::Float32,
            ExportDither::None
        ));
    }

    #[test]
    fn triangular_dither_changes_quantized_values() {
        // A constant sub-LSB signal should quantize to 0 without dither.
        let buffer = vec![0.00001_f32; 64];
        let (without_dither, _) =
            quantize_samples_for_bit_depth(&buffer, ExportBitDepth::Int16, ExportDither::None);
        assert!(without_dither.iter().all(|&s| s == 0));

        // With triangular dither the same signal should produce non-zero values
        // on average, confirming the dither breaks the quantization threshold.
        let (with_dither, _) = quantize_samples_for_bit_depth(
            &buffer,
            ExportBitDepth::Int16,
            ExportDither::Triangular,
        );
        assert_ne!(with_dither, without_dither);
        let sum: i64 = with_dither.iter().map(|&s| s as i64).sum();
        assert_ne!(sum, 0);
    }

    #[test]
    fn rectangular_dither_is_zero_mean_over_many_samples() {
        let buffer = vec![0.0_f32; 4096];
        let (quantized, _) = quantize_samples_for_bit_depth(
            &buffer,
            ExportBitDepth::Int16,
            ExportDither::Rectangular,
        );
        let sum: i64 = quantized.iter().map(|&s| s as i64).sum();
        // Allow a generous tolerance; the mean should be much smaller than the
        // typical dither amplitude.
        assert!(sum.abs() < 1000, "rectangular dither sum was {sum}");
    }

    #[test]
    fn triangular_dither_is_zero_mean_over_many_samples() {
        let buffer = vec![0.0_f32; 4096];
        let (quantized, _) = quantize_samples_for_bit_depth(
            &buffer,
            ExportBitDepth::Int16,
            ExportDither::Triangular,
        );
        let sum: i64 = quantized.iter().map(|&s| s as i64).sum();
        assert!(sum.abs() < 1000, "triangular dither sum was {sum}");
    }

    #[test]
    fn dither_preserves_silence_for_float_export() {
        let buffer = vec![0.0_f32; 64];
        let (with_dither, bits) = quantize_samples_for_bit_depth(
            &buffer,
            ExportBitDepth::Float32,
            ExportDither::Triangular,
        );
        assert_eq!(bits, 24);
        assert!(with_dither.iter().all(|&s| s == 0));
    }
}
