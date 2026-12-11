use anyhow::{Context, Result, anyhow, ensure};
use maolan_vocal::download_progress::ipc_stdout;
use maolan_vocal::ipc::{
    IPC_MODE_ENV, VocalError, VocalProgress, VocalRequest, VocalResponse, read_ipc_message,
    write_ipc_message,
};
use maolan_vocal::{RvcPipeline, audio};
use std::io::{self, Write};
use std::panic::{self, AssertUnwindSafe};

fn main() -> Result<()> {
    if std::env::var_os(IPC_MODE_ENV).is_none() {
        eprintln!("maolan-vocal is a worker launched by the Maolan DAW");
        return Ok(());
    }

    let mut stdin = io::stdin().lock();
    let mut stdout = ipc_stdout();
    let request: VocalRequest = read_ipc_message(&mut stdin)?;
    match panic::catch_unwind(AssertUnwindSafe(|| run_conversion(&request, &mut stdout))) {
        Ok(Ok(response)) => {
            write_ipc_message(&mut stdout, &response)?;
            Ok(())
        }
        Ok(Err(err)) => {
            let error = VocalError {
                error: format!("{err:#}"),
            };
            let _ = write_ipc_message(&mut stdout, &error);
            Err(err)
        }
        Err(payload) => {
            let message = payload
                .downcast_ref::<&str>()
                .map(|value| (*value).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            let err = anyhow!("vocal worker panicked: {message}");
            let _ = write_ipc_message(
                &mut stdout,
                &VocalError {
                    error: err.to_string(),
                },
            );
            Err(err)
        }
    }
}

fn run_conversion(request: &VocalRequest, stdout: &mut impl Write) -> Result<VocalResponse> {
    ensure!(request.length_frames > 0, "clip region must not be empty");
    ensure!(request.config.target_sr > 0, "invalid output sample rate");
    progress(stdout, "input", 0.0, "Reading clip audio")?;
    let (samples, channels, source_rate) = audio::read_wav_interleaved(&request.input_path)?;
    let target_rate = request.config.target_sr;
    let source_offset = timeline_frame_to_source(request.offset_frames, source_rate, target_rate);
    let source_length = timeline_frame_to_source(request.length_frames, source_rate, target_rate);
    let mono = mono_region(&samples, channels, source_offset, source_length)?;

    progress(stdout, "model", 0.1, "Loading voice models")?;
    let pipeline =
        RvcPipeline::new(request.config.clone()).context("failed to load RVC pipeline")?;
    progress(stdout, "conversion", 0.4, "Converting clip")?;
    let converted = pipeline.infer(&mono, source_rate)?;
    let frames = converted.len();
    let rendered = duplicate_channels(&converted, channels);

    if let Some(parent) = request.output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    progress(stdout, "output", 0.9, "Writing converted clip")?;
    audio::write_wav_interleaved(&request.output_path, &rendered, channels, target_rate)?;
    Ok(VocalResponse {
        channels,
        frames,
        sample_rate_hz: target_rate,
    })
}

fn timeline_frame_to_source(frame: usize, source_rate: u32, timeline_rate: u32) -> usize {
    let scaled =
        (frame as u128 * source_rate as u128 + timeline_rate as u128 / 2) / timeline_rate as u128;
    usize::try_from(scaled).unwrap_or(usize::MAX)
}

fn mono_region(
    samples: &[f32],
    channels: usize,
    offset_frames: usize,
    length_frames: usize,
) -> Result<Vec<f32>> {
    ensure!(channels > 0, "audio must have at least one channel");
    ensure!(
        samples.len().is_multiple_of(channels),
        "interleaved input is not a whole number of frames"
    );
    let input_frames = samples.len() / channels;
    ensure!(
        offset_frames < input_frames,
        "clip offset is outside the source"
    );
    let end = offset_frames
        .saturating_add(length_frames)
        .min(input_frames);
    ensure!(end > offset_frames, "clip region must not be empty");

    let mut mono = Vec::with_capacity(end - offset_frames);
    for frame in offset_frames..end {
        let start = frame * channels;
        let sum = samples[start..start + channels].iter().sum::<f32>();
        mono.push(sum / channels as f32);
    }
    Ok(mono)
}

fn duplicate_channels(samples: &[f32], channels: usize) -> Vec<f32> {
    let mut output = Vec::with_capacity(samples.len() * channels);
    for &sample in samples {
        for _ in 0..channels {
            output.push(sample);
        }
    }
    output
}

fn progress(stdout: &mut impl Write, phase: &str, progress: f32, operation: &str) -> Result<()> {
    write_ipc_message(
        stdout,
        &VocalProgress {
            phase: phase.to_string(),
            progress,
            operation: operation.to_string(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{duplicate_channels, mono_region, timeline_frame_to_source};

    #[test]
    fn timeline_region_is_scaled_to_source_rate() {
        assert_eq!(timeline_frame_to_source(48_000, 16_000, 48_000), 16_000);
        assert_eq!(timeline_frame_to_source(9_600, 16_000, 48_000), 3_200);
        assert_eq!(timeline_frame_to_source(1_600, 48_000, 16_000), 4_800);
    }

    #[test]
    fn region_contains_only_requested_frames() {
        let samples = [0.0, 1.0, 0.5, -0.5, 1.0, 1.0, -1.0, -1.0];
        let mono = mono_region(&samples, 2, 1, 2).expect("region");
        assert_eq!(mono, vec![0.0, 1.0]);
    }

    #[test]
    fn output_channels_match_input_channels() {
        assert_eq!(
            duplicate_channels(&[0.25, -0.5], 2),
            [0.25, 0.25, -0.5, -0.5]
        );
    }
}
