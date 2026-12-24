use super::*;
use crate::message::VocalConversionDirection;
use maolan_vocal::ipc::VocalRequest;

impl Maolan {
    pub(super) fn handle_vocal_message(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::ClipConvertVocal {
                track_idx,
                clip_idx,
                direction,
            } => self.start_vocal_conversion(track_idx, clip_idx, direction),
            Message::ClipVocalConversionCancel => {
                #[cfg(unix)]
                if let Some(pid) = self.generate.clip_vocal_process_id.take() {
                    use nix::sys::signal::{self, Signal};
                    use nix::unistd::Pid;
                    let _ = signal::kill(Pid::from_raw(pid as i32), Signal::SIGTERM);
                }
                if let Some(handle) = self.generate.clip_vocal_abort_handle.take() {
                    handle.abort();
                }
                self.generate.clip_vocal_in_progress = false;
                self.generate.clip_vocal_progress = 0.0;
                self.generate.clip_vocal_operation = None;
                self.generate.clip_vocal_clip_name.clear();
                self.info("Vocal conversion cancelled");
                Task::none()
            }
            Message::ClipVocalConversionProgress {
                clip_name,
                progress,
                operation,
            } => {
                self.generate.clip_vocal_progress = progress.clamp(0.0, 1.0);
                self.generate.clip_vocal_operation = operation.clone();
                let percent = (self.generate.clip_vocal_progress * 100.0).round() as u16;
                self.state.write().expect("state lock poisoned").message = match operation {
                    Some(operation) => {
                        format!("Vocal conversion '{clip_name}' ({percent}%): {operation}")
                    }
                    None => format!("Vocal conversion '{clip_name}' ({percent}%)"),
                };
                Task::none()
            }
            Message::ClipVocalConversionFinished {
                track_idx,
                clip_index,
                clip_name,
                clip_start,
                direction,
                result,
            } => {
                self.generate.clip_vocal_in_progress = false;
                self.generate.clip_vocal_progress = 0.0;
                self.generate.clip_vocal_operation = None;
                self.generate.clip_vocal_abort_handle = None;
                self.generate.clip_vocal_clip_name.clear();
                #[cfg(unix)]
                {
                    self.generate.clip_vocal_process_id = None;
                }

                let (new_name, new_length) = match result {
                    Ok(result) => result,
                    Err(err) => {
                        self.error(format!("Vocal conversion failed for '{clip_name}': {err}"));
                        return Task::none();
                    }
                };
                let clip_state = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .tracks
                        .iter()
                        .find(|track| track.name == track_idx)
                        .and_then(|track| track.audio.clips.get(clip_index))
                        .map(|clip| {
                            (
                                clip.name.clone(),
                                clip.start,
                                clip.fade_enabled,
                                clip.fade_in_samples,
                                clip.fade_out_samples,
                            )
                        })
                };
                let Some((current_name, current_start, fade_enabled, fade_in, fade_out)) =
                    clip_state
                else {
                    self.warning("Converted clip finished, but the original clip no longer exists");
                    return Task::none();
                };
                if current_name != clip_name || current_start != clip_start {
                    self.warning("Discarded stale vocal conversion result");
                    if let Some(session_root) = &self.session_dir {
                        let _ = std::fs::remove_file(session_root.join(new_name));
                    }
                    return Task::none();
                }

                self.info(format!("Converted '{clip_name}' ({})", direction.label()));
                self.send(vocal_result_actions(
                    track_idx,
                    clip_index,
                    clip_start,
                    new_name,
                    new_length,
                    (fade_enabled, fade_in, fade_out),
                ))
            }
            _ => Task::none(),
        }
    }

    fn start_vocal_conversion(
        &mut self,
        track_idx: String,
        clip_idx: usize,
        direction: VocalConversionDirection,
    ) -> Task<Message> {
        if self.generate.clip_vocal_in_progress {
            self.warning("Another vocal conversion is already in progress");
            return Task::none();
        }
        let Some(session_root) = self.session_dir.clone() else {
            self.warning("Vocal conversion requires an opened/saved session");
            return Task::none();
        };
        let clip = {
            let state = self.state.read().expect("state lock poisoned");
            state
                .tracks
                .iter()
                .find(|track| track.name == track_idx)
                .and_then(|track| track.audio.clips.get(clip_idx))
                .cloned()
        };
        let Some(clip) = clip else {
            return Task::none();
        };
        if clip.is_group() || clip.length == 0 {
            self.warning("Select a non-empty audio clip for vocal conversion");
            return Task::none();
        }

        let source_name = clip
            .pitch_correction_preview_name
            .as_ref()
            .or(clip.pitch_correction_source_name.as_ref())
            .unwrap_or(&clip.name);
        let source_path = std::path::PathBuf::from(source_name);
        let input_path = if source_path.is_absolute() {
            source_path
        } else {
            session_root.join(source_path)
        };
        if !input_path.is_file() {
            self.error(format!(
                "Vocal conversion source does not exist: {}",
                input_path.display()
            ));
            return Task::none();
        }

        let input_stem = std::path::Path::new(&clip.name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("clip");
        let output_stem = format!(
            "{}-{}",
            Self::sanitize_generated_track_base_name(input_stem),
            direction.output_suffix()
        );
        let output_rel =
            match Self::unique_import_rel_path(&session_root, "audio", &output_stem, "wav") {
                Ok(path) => path,
                Err(err) => {
                    self.error(format!("Failed to prepare vocal output path: {err}"));
                    return Task::none();
                }
            };
        let output_name = output_rel.replace('\\', "/");
        let output_path = session_root.join(output_rel);
        let config = maolan_vocal::RvcConfig {
            pitch_shift_semitones: direction.pitch_shift_semitones(),
            target_sr: self.transport.playback_rate_hz.round().max(1.0) as u32,
            ..Default::default()
        };
        let request = VocalRequest {
            input_path,
            output_path,
            offset_frames: clip.offset,
            length_frames: clip.length,
            config,
        };

        self.generate.clip_vocal_in_progress = true;
        self.generate.clip_vocal_progress = 0.0;
        self.generate.clip_vocal_clip_name = clip.name.clone();
        self.generate.clip_vocal_operation = Some("Launching vocal worker".to_string());
        self.state
            .write()
            .expect("state lock poisoned")
            .clip_context_menu = None;

        let (pid, process) = match Self::spawn_vocal_process(&request) {
            Ok(result) => result,
            Err(err) => {
                self.generate.clip_vocal_in_progress = false;
                self.generate.clip_vocal_operation = None;
                self.error(err);
                return Task::none();
            }
        };
        #[cfg(unix)]
        {
            self.generate.clip_vocal_process_id = Some(pid);
        }
        #[cfg(not(unix))]
        let _ = pid;

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let clip_name = clip.name.clone();
        let progress_clip_name = clip_name.clone();
        let clip_start = clip.start;
        let task_handle = tokio::spawn(async move {
            let tx_progress = tx.clone();
            let result = tokio::task::spawn_blocking(move || {
                Self::communicate_with_vocal_process(process, |phase, progress, operation| {
                    let progress = match phase {
                        "input" => progress * 0.05,
                        "download" => 0.05 + progress * 0.35,
                        "model" => 0.4 + progress * 0.1,
                        "conversion" => 0.5 + progress * 0.35,
                        "output" => 0.85 + progress * 0.15,
                        _ => progress,
                    };
                    let _ = tx_progress.send(Message::ClipVocalConversionProgress {
                        clip_name: progress_clip_name.clone(),
                        progress: progress.clamp(0.0, 1.0),
                        operation: Some(format!("{phase}: {operation}")),
                    });
                })
            })
            .await;

            let result = match result {
                Ok(Ok(response)) => Ok((output_name, response.frames)),
                Ok(Err(err)) => Err(err),
                Err(err) => Err(format!("vocal worker task failed: {err}")),
            };
            let _ = tx.send(Message::ClipVocalConversionFinished {
                track_idx,
                clip_index: clip_idx,
                clip_name,
                clip_start,
                direction,
                result,
            });
        });
        self.generate.clip_vocal_abort_handle = Some(task_handle.abort_handle());

        Task::run(
            maolan_widgets::iced::futures::stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|msg| (msg, rx))
            }),
            |msg| msg,
        )
    }
}

fn vocal_result_actions(
    track_idx: String,
    clip_index: usize,
    clip_start: usize,
    new_name: String,
    new_length: usize,
    fades: (bool, usize, usize),
) -> Action {
    let (fade_enabled, fade_in, fade_out) = fades;
    let new_length = new_length.max(1);
    let fade_in = clamp_fade_samples(fade_enabled, fade_in.min(new_length / 2));
    let fade_out = clamp_fade_samples(fade_enabled, fade_out.min(new_length / 2));
    Action::ApplyGroupedActions(vec![
        Action::SetClipBounds {
            track_name: track_idx.clone(),
            clip_index,
            kind: Kind::Audio,
            start: clip_start,
            length: new_length,
            offset: 0,
        },
        Action::SetClipSourceName {
            track_name: track_idx.clone(),
            kind: Kind::Audio,
            clip_index,
            name: new_name,
        },
        Action::SetClipPitchCorrection {
            track_name: track_idx.clone(),
            clip_index,
            layer_id: None,
            preview_name: None,
            source_name: None,
            source_offset: None,
            source_length: None,
            pitch_correction_points: Vec::new(),
            pitch_correction_frame_likeness: None,
            pitch_correction_inertia_ms: None,
            pitch_correction_formant_compensation: None,
        },
        Action::SetClipFade {
            track_name: track_idx,
            clip_index,
            kind: Kind::Audio,
            fade_enabled,
            fade_in_samples: fade_in,
            fade_out_samples: fade_out,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_shift_one_octave() {
        assert_eq!(
            VocalConversionDirection::MaleToFemale.pitch_shift_semitones(),
            12
        );
        assert_eq!(
            VocalConversionDirection::FemaleToMale.pitch_shift_semitones(),
            -12
        );
    }

    #[test]
    fn result_targets_only_the_converted_clip() {
        let action = vocal_result_actions(
            "track".to_string(),
            2,
            48_000,
            "audio/converted.wav".to_string(),
            9_600,
            (true, 500, 600),
        );
        let Action::ApplyGroupedActions(actions) = action else {
            panic!("expected grouped clip actions");
        };
        assert_eq!(actions.len(), 4);
        assert!(matches!(
            &actions[0],
            Action::SetClipBounds {
                track_name,
                clip_index: 2,
                kind: Kind::Audio,
                start: 48_000,
                length: 9_600,
                offset: 0,
            } if track_name == "track"
        ));
        assert!(matches!(
            &actions[1],
            Action::SetClipSourceName {
                track_name,
                clip_index: 2,
                kind: Kind::Audio,
                name,
            } if track_name == "track" && name == "audio/converted.wav"
        ));
        assert!(matches!(
            &actions[2],
            Action::SetClipPitchCorrection {
                track_name,
                clip_index: 2,
                layer_id: None,
                preview_name: None,
                source_name: None,
                source_offset: None,
                source_length: None,
                pitch_correction_points,
                pitch_correction_frame_likeness: None,
                pitch_correction_inertia_ms: None,
                pitch_correction_formant_compensation: None,
            } if track_name == "track" && pitch_correction_points.is_empty()
        ));
        assert!(matches!(
            &actions[3],
            Action::SetClipFade {
                track_name,
                clip_index: 2,
                kind: Kind::Audio,
                fade_enabled: true,
                fade_in_samples: 500,
                fade_out_samples: 600,
            } if track_name == "track"
        ));
    }
}
