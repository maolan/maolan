use crate::cli::support::{ExportSessionData, ExportTrack};
use maolan_engine::{
    audio_codec::{AudioDither, AudioEncodeFormat, WavBitDepth},
    client::Client,
    message::{
        Action, AudioClipData, MIXDOWN_BOUNCE_TRACK_KEY, Message as EngineMessage,
        OfflineBounceStem, OfflineStemOutput,
    },
};
use std::{
    collections::BTreeSet,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRange {
    Session,
    Loop,
    Punch,
    All,
}

impl fmt::Display for ExportRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session => write!(formatter, "Session"),
            Self::Loop => write!(formatter, "Loop"),
            Self::Punch => write!(formatter, "Punch"),
            Self::All => write!(formatter, "All"),
        }
    }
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
pub const EXPORT_RANGE_ALL: [ExportRange; 4] = [
    ExportRange::Session,
    ExportRange::Loop,
    ExportRange::Punch,
    ExportRange::All,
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
    pub export_range: ExportRange,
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
            export_range: ExportRange::Session,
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

pub async fn export_session<F>(
    client: &Client,
    session: &ExportSessionData,
    session_root: &Path,
    export_base_path: &Path,
    settings: &ExportSettings,
    mut progress_callback: F,
) -> io::Result<Vec<PathBuf>>
where
    F: FnMut(f32, Option<String>),
{
    let _ = session_root;
    validate_export_settings(settings, session).map_err(io::Error::other)?;
    let total_length = session
        .tracks
        .iter()
        .flat_map(|track| track.audio_clips.iter())
        .map(audio_clip_end)
        .max()
        .unwrap_or(0);
    if total_length == 0 {
        return Err(io::Error::other("No audio clips found. Nothing to export."));
    }
    let (range_start, range_end) = selected_export_range(session, settings, total_length)?;
    let length_samples = range_end - range_start;
    let formats = settings.selected_formats();
    let is_mixdown = matches!(settings.render_mode, ExportRenderMode::Mixdown);
    let has_solo = session.tracks.iter().any(|track| track.soloed);
    let export_parent = export_base_path.parent().unwrap_or_else(|| Path::new("."));
    let export_stem = export_base_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("export");
    let stem_dir = export_parent.join(format!("{export_stem}_stems"));
    if !is_mixdown {
        fs::create_dir_all(&stem_dir)?;
    }
    let stem_mode_label = if matches!(settings.render_mode, ExportRenderMode::StemsPreFader) {
        "pre"
    } else {
        "post"
    };
    let selected_tracks: Vec<&ExportTrack> = session
        .tracks
        .iter()
        .filter(|track| !track.muted && (!has_solo || track.soloed))
        .collect();
    if !is_mixdown && selected_tracks.is_empty() {
        return Err(io::Error::other("No tracks are eligible for stem export"));
    }

    let mut requests = Vec::new();
    let mut outputs = Vec::new();
    let mut temporary_files = Vec::new();
    if is_mixdown {
        let path = export_parent.join(format!(".{export_stem}_mixdown_{}.wav", std::process::id()));
        temporary_files.push(path.clone());
        requests.push(OfflineBounceStem {
            track_name: MIXDOWN_BOUNCE_TRACK_KEY.to_string(),
            start_sample: range_start,
            length_samples,
            sample_rate: settings.sample_rate_hz,
            limiter_ceiling: None,
            automation_lanes: vec![],
            apply_fader: true,
            outputs: vec![OfflineStemOutput {
                path: path.to_string_lossy().to_string(),
                format: maolan_engine::audio_codec::AudioEncodeFormat::Wav(
                    maolan_engine::audio_codec::WavBitDepth::Float32,
                ),
                dither: maolan_engine::audio_codec::AudioDither::None,
            }],
        });
        outputs.push((export_base_path.to_path_buf(), path));
    } else {
        for track in selected_tracks {
            let safe_name = sanitize_export_component(&track.name);
            let path = stem_dir.join(format!(
                ".{safe_name}_{}_{}.wav",
                std::process::id(),
                requests.len()
            ));
            temporary_files.push(path.clone());
            requests.push(OfflineBounceStem {
                track_name: track.name.clone(),
                start_sample: range_start,
                length_samples,
                sample_rate: settings.sample_rate_hz,
                limiter_ceiling: None,
                automation_lanes: vec![],
                apply_fader: matches!(settings.render_mode, ExportRenderMode::StemsPostFader),
                outputs: vec![OfflineStemOutput {
                    path: path.to_string_lossy().to_string(),
                    format: maolan_engine::audio_codec::AudioEncodeFormat::Wav(
                        maolan_engine::audio_codec::WavBitDepth::Float32,
                    ),
                    dither: maolan_engine::audio_codec::AudioDither::None,
                }],
            });
            outputs.push((
                stem_dir.join(format!("{safe_name}_{stem_mode_label}")),
                path,
            ));
        }
    }

    progress_callback(0.05, Some("Rendering with engine".to_string()));
    let bounced = run_engine_bounce(
        client,
        requests,
        is_mixdown.then(|| settings.hw_out_ports.iter().copied().collect()),
        &mut progress_callback,
    )
    .await?;
    if bounced.len() != outputs.len() {
        for path in &temporary_files {
            let _ = fs::remove_file(path);
        }
        return Err(io::Error::other("Engine returned an incomplete export"));
    }

    let mut written = Vec::new();
    for (idx, (base, temporary)) in outputs.iter().enumerate() {
        let (mut samples, channels, decoded_rate) =
            maolan_engine::audio_codec::decode_audio_to_f32_interleaved_sync(temporary)?;
        if settings.normalize {
            apply_export_normalization(
                &mut samples,
                ExportNormalizeParams {
                    mode: settings.normalize_mode,
                    target_dbfs: settings.normalize_dbfs,
                    target_lufs: settings.normalize_lufs,
                    true_peak_dbtp: settings.normalize_dbtp,
                    tp_limiter: settings.normalize_tp_limiter,
                    sample_rate: decoded_rate as i32,
                    output_channels: channels,
                },
            )?;
        }
        apply_master_limiter(
            &mut samples,
            settings.master_limiter,
            settings.master_limiter_ceiling_dbtp,
        );
        for format in &formats {
            let path = base.with_extension(export_format_extension(*format));
            write_export_audio(ExportWriteRequest {
                export_path: &path,
                mixed_buffer: &samples,
                sample_rate: decoded_rate as i32,
                output_channels: channels,
                bit_depth: settings.bit_depth,
                dither: settings.dither,
                format: *format,
            })?;
            written.push(path);
        }
        let _ = fs::remove_file(temporary);
        progress_callback(
            0.8 + 0.2 * (idx + 1) as f32 / outputs.len().max(1) as f32,
            Some("Writing export".to_string()),
        );
    }
    if settings.realtime_fallback {
        let seconds = length_samples as f64 / settings.sample_rate_hz.max(1) as f64;
        tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
    }
    progress_callback(1.0, Some("Complete".to_string()));
    Ok(written)
}

async fn run_engine_bounce<F>(
    client: &Client,
    stems: Vec<OfflineBounceStem>,
    mixdown_hw_out_ports: Option<Vec<usize>>,
    progress_callback: &mut F,
) -> io::Result<Vec<OfflineBounceStem>>
where
    F: FnMut(f32, Option<String>),
{
    let mut rx = client.subscribe().await;
    client
        .send(EngineMessage::Request(Action::StemsOfflineBounce {
            stems,
            mixdown_hw_out_ports,
        }))
        .await
        .map_err(io::Error::other)?;
    while let Some(message) = rx.recv().await {
        match message {
            EngineMessage::Response(Ok(Action::StemsOfflineBounceProgress {
                progress,
                operation,
            })) => progress_callback(0.05 + progress * 0.7, operation),
            EngineMessage::Response(Ok(Action::StemsOfflineBounced { stems })) => {
                return Ok(stems);
            }
            EngineMessage::Response(Ok(Action::StemsOfflineBounceCanceled)) => {
                return Err(io::Error::other("Export cancelled"));
            }
            EngineMessage::Response(Err(error)) => return Err(io::Error::other(error)),
            _ => {}
        }
    }
    Err(io::Error::other("Engine disconnected during export"))
}

fn selected_export_range(
    session: &ExportSessionData,
    settings: &ExportSettings,
    total_length: usize,
) -> io::Result<(usize, usize)> {
    let range = match settings.export_range {
        ExportRange::Session => session.session_range,
        ExportRange::Loop => session.loop_range,
        ExportRange::Punch => session.punch_range,
        ExportRange::All => Some((0, total_length)),
    }
    .ok_or_else(|| {
        io::Error::other(format!(
            "The selected export range ({}) is not available",
            settings.export_range
        ))
    })?;
    if range.1 <= range.0 {
        return Err(io::Error::other("Export range must have a positive length"));
    }
    Ok(range)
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
mod export_range_tests {
    use super::*;

    #[test]
    fn selected_export_range_uses_session_transport_ranges() {
        let session = ExportSessionData {
            session_range: Some((10, 20)),
            loop_range: Some((30, 50)),
            punch_range: Some((60, 90)),
            ..Default::default()
        };
        let mut settings = ExportSettings::new(48_000, 2);
        settings.export_range = ExportRange::Loop;
        assert_eq!(
            selected_export_range(&session, &settings, 100).expect("loop range"),
            (30, 50)
        );
        settings.export_range = ExportRange::All;
        assert_eq!(
            selected_export_range(&session, &settings, 100).expect("all range"),
            (0, 100)
        );
    }

    #[test]
    fn selected_export_range_rejects_missing_range() {
        let session = ExportSessionData::default();
        let mut settings = ExportSettings::new(48_000, 2);
        settings.export_range = ExportRange::Loop;
        let error = selected_export_range(&session, &settings, 100)
            .expect_err("missing loop should fail")
            .to_string();
        assert!(error.contains("Loop"));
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
