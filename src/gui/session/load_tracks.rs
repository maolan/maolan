use super::*;

impl Maolan {
    pub(in crate::gui) fn restore_session_tracks(
        &mut self,
        session: &Value,
        session_root: &Path,
        restore_actions: &mut Vec<Action>,
        warnings: &mut Vec<String>,
        frozen_tracks: &mut Vec<String>,
    ) -> std::io::Result<()> {
        // Session files list tracks in display order, which can place folder
        // children before their parent folder. TrackSetParent is rejected when
        // the parent does not exist yet, so parenting actions are collected
        // here and queued after every AddTrack below.
        let mut deferred_parent_actions: Vec<Action> = Vec::new();
        if let Some(arr) = session["tracks"].as_array() {
            for track in arr {
                let name = {
                    if let Some(value) = track["name"].as_str() {
                        value.to_string()
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'name' in track",
                        ));
                    }
                };

                if let (Some(x), Some(y)) = (
                    track["position"]["x"].as_f64(),
                    track["position"]["y"].as_f64(),
                ) {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_positions
                        .insert(name.clone(), Point::new(x as f32, y as f32));
                }

                if let Some(height) = track["height"].as_f64() {
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_heights
                        .insert(name.clone(), height as f32);
                }

                if let Some(lanes_value) = track.get("automation_lanes")
                    && let Ok(lanes) = serde_json::from_value::<
                        Vec<crate::state::TrackAutomationLane>,
                    >(lanes_value.clone())
                {
                    let mode = track
                        .get("automation_mode")
                        .and_then(|value| {
                            serde_json::from_value::<crate::message::TrackAutomationMode>(
                                value.clone(),
                            )
                            .ok()
                        })
                        .unwrap_or(crate::message::TrackAutomationMode::Read);
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_automation
                        .insert(name.clone(), (lanes, mode));
                    restore_actions.push(Action::SetTrackAutomationLanes {
                        track_name: name.clone(),
                        lanes: lanes_value.clone(),
                        mode: mode.into(),
                    });
                }

                let audio_ins = {
                    if let Some(value) = track["audio"]["ins"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'audio_ins' in track",
                        ));
                    }
                };
                let midi_ins = {
                    if let Some(value) = track["midi"]["ins"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'midi_ins' in track",
                        ));
                    }
                };
                let audio_outs = {
                    if let Some(value) = track["audio"]["outs"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'audio_outs' in track",
                        ));
                    }
                };
                let midi_outs = {
                    if let Some(value) = track["midi"]["outs"].as_u64() {
                        value as usize
                    } else {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidInput,
                            "No 'midi_outs' in track",
                        ));
                    }
                };
                let primary_audio_ins = track
                    .get("primary_audio_ins")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as usize)
                    .unwrap_or(audio_ins);
                let primary_audio_outs = track
                    .get("primary_audio_outs")
                    .and_then(|value| value.as_u64())
                    .map(|value| value as usize)
                    .unwrap_or(audio_outs);
                let folder = track
                    .get("is_folder")
                    .and_then(|value| value.as_bool())
                    .unwrap_or(false);
                let mixosc_addr = track
                    .get("mixosc_addr")
                    .and_then(|value| value.as_str())
                    .map(String::from);
                restore_actions.push(Action::AddTrack {
                    name: name.clone(),
                    audio_ins: primary_audio_ins.min(audio_ins),
                    audio_outs: primary_audio_outs.min(audio_outs),
                    midi_ins,
                    midi_outs,
                    folder,
                    mixosc_addr,
                });
                if track.get("pitch_content_kind").is_some() {
                    restore_actions.push(Action::TrackSetContentKind {
                        track_name: name.clone(),
                        content_kind: match track.get("pitch_content_kind").and_then(Value::as_str)
                        {
                            Some("vocal") => maolan_engine::message::PitchContentKind::Vocal,
                            _ => maolan_engine::message::PitchContentKind::Instrument,
                        },
                    });
                }
                for _ in primary_audio_ins.min(audio_ins)..audio_ins {
                    restore_actions.push(Action::TrackAddAudioInput(name.clone()));
                }
                for _ in primary_audio_outs.min(audio_outs)..audio_outs {
                    restore_actions.push(Action::TrackAddAudioOutput(name.clone()));
                }
                if let Ok(mpe_state) = serde_json::from_value::<maolan_engine::midi::mpe::MpeState>(
                    track["mpe_state"].clone(),
                ) {
                    Self::push_mpe_restore_actions(&name, &mpe_state, restore_actions);
                }
                let extra_input_latency_samples = track
                    .get("extra_input_latency_samples")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                let extra_output_latency_samples = track
                    .get("extra_output_latency_samples")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as usize;
                if extra_input_latency_samples != 0 || extra_output_latency_samples != 0 {
                    restore_actions.push(Action::TrackSetExtraLatency {
                        track_name: name.clone(),
                        input_samples: extra_input_latency_samples,
                        output_samples: extra_output_latency_samples,
                    });
                }
                if let Some(value) = track["level"].as_f64()
                    && value.is_finite()
                {
                    restore_actions.push(Action::TrackLevel(name.clone(), value as f32));
                }
                if let Some(value) = track["balance"].as_f64()
                    && value.is_finite()
                {
                    restore_actions.push(Action::TrackBalance(name.clone(), value as f32));
                }
                if let Some(value) = track["armed"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleArm(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'armed' is not boolean",
                    ));
                }
                if let Some(value) = track["muted"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleMute(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'muted' is not boolean",
                    ));
                }
                if let Some(value) = track["soloed"].as_bool() {
                    if value {
                        restore_actions.push(Action::TrackToggleSolo(name.clone()));
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'soloed' is not boolean",
                    ));
                }
                {
                    let is_folder = track
                        .get("is_folder")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let folder_open = track
                        .get("folder_open")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let parent_track = track
                        .get("parent_track")
                        .and_then(Value::as_str)
                        .map(String::from);
                    self.state
                        .write()
                        .expect("state lock poisoned")
                        .pending_track_folder_state
                        .insert(name.clone(), (is_folder, folder_open, parent_track.clone()));
                    if is_folder {
                        restore_actions.push(Action::TrackSetFolder {
                            track_name: name.clone(),
                            is_folder: true,
                        });
                    }
                    if let Some(ref parent) = parent_track {
                        deferred_parent_actions.push(Action::TrackSetParent {
                            track_name: name.clone(),
                            parent_name: Some(parent.clone()),
                        });
                    }
                }
                if track
                    .get("phase_inverted")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    restore_actions.push(Action::TrackTogglePhase(name.clone()));
                }
                if let Some(values) = track["input_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if value.as_bool().unwrap_or(false) {
                            restore_actions.push(Action::TrackToggleInputMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                } else if let Some(value) = track["input_monitor"].as_bool() {
                    // legacy per-track boolean
                    if value {
                        restore_actions.push(Action::TrackToggleInputMonitor {
                            track_name: name.clone(),
                            lane: 0,
                        });
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'input_monitor' is not a boolean or array",
                    ));
                }
                if let Some(values) = track["disk_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if !value.as_bool().unwrap_or(true) {
                            restore_actions.push(Action::TrackToggleDiskMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                } else if let Some(value) = track["disk_monitor"].as_bool() {
                    // legacy per-track boolean
                    if !value {
                        restore_actions.push(Action::TrackToggleDiskMonitor {
                            track_name: name.clone(),
                            lane: 0,
                        });
                    }
                } else {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "'disk_monitor' is not a boolean or array",
                    ));
                }
                if let Some(values) = track["midi_input_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if value.as_bool().unwrap_or(false) {
                            restore_actions.push(Action::TrackToggleMidiInputMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                }
                if let Some(values) = track["midi_disk_monitor"].as_array() {
                    for (lane, value) in values.iter().enumerate() {
                        if !value.as_bool().unwrap_or(true) {
                            restore_actions.push(Action::TrackToggleMidiDiskMonitor {
                                track_name: name.clone(),
                                lane,
                            });
                        }
                    }
                }
                if let Some(value) = track.get("midi_lane_channels")
                    && let Ok(channels) = serde_json::from_value::<Vec<Option<u8>>>(value.clone())
                {
                    for (lane, channel) in channels.into_iter().enumerate() {
                        restore_actions.push(Action::TrackSetMidiLaneChannel {
                            track_name: name.clone(),
                            lane,
                            channel,
                        });
                    }
                }
                if let Some(value) = track["midi"].get("editor_view_mode")
                    && let Ok(mode) =
                        serde_json::from_value::<crate::message::MidiEditorViewMode>(value.clone())
                {
                    self.pending
                        .pending_track_midi_editor_view_mode
                        .insert(name.clone(), mode);
                }
                if track["frozen"].as_bool().unwrap_or(false) {
                    frozen_tracks.push(name.clone());
                }
                if track["is_master"].as_bool().unwrap_or(false) {
                    restore_actions.push(Action::TrackToggleMaster(name.clone()));
                }
                if let Some(color_obj) = track["color"].as_object()
                    && let (Some(r), Some(g), Some(b), Some(a)) = (
                        color_obj.get("r").and_then(|v| v.as_f64()),
                        color_obj.get("g").and_then(|v| v.as_f64()),
                        color_obj.get("b").and_then(|v| v.as_f64()),
                        color_obj.get("a").and_then(|v| v.as_f64()),
                    )
                {
                    restore_actions.push(Action::TrackSetColor {
                        track_name: name.clone(),
                        color: Some(maolan_engine::message::TrackColor {
                            r: r as f32,
                            g: g as f32,
                            b: b as f32,
                            a: a as f32,
                        }),
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_volume"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Volume,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_balance"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Balance,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_mute"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Mute,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_solo"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Solo,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_arm"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::Arm,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_input_monitor"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::InputMonitor,
                        binding,
                    });
                }
                if let Ok(binding) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(track["midi_learn_disk_monitor"].clone())
                    && binding.is_some()
                {
                    restore_actions.push(Action::TrackSetMidiLearnBinding {
                        track_name: name.clone(),
                        target: maolan_engine::message::TrackMidiLearnTarget::DiskMonitor,
                        binding,
                    });
                }
                let frozen_audio_backup: Vec<crate::state::AudioClip> =
                    serde_json::from_value(track["frozen_audio_backup"].clone())
                        .unwrap_or_default();
                let frozen_midi_backup: Vec<crate::state::MIDIClip> =
                    serde_json::from_value(track["frozen_midi_backup"].clone()).unwrap_or_default();
                let frozen_render_clip =
                    track["frozen_render_clip"].as_str().map(|s| s.to_string());
                if !frozen_audio_backup.is_empty()
                    || !frozen_midi_backup.is_empty()
                    || frozen_render_clip.is_some()
                {
                    self.pending.pending_track_freeze_restore.insert(
                        name.clone(),
                        (frozen_audio_backup, frozen_midi_backup, frozen_render_clip),
                    );
                }

                if let Some(audio_clips) = track["audio"]["clips"].as_array() {
                    for clip in audio_clips {
                        let clip_name = clip["name"].as_str().unwrap_or("").to_string();
                        let start = clip["start"].as_u64().unwrap_or(0) as usize;
                        let length = clip["length"].as_u64().unwrap_or(0) as usize;
                        let offset = clip["offset"].as_u64().unwrap_or(0) as usize;
                        let input_channel = clip["input_channel"].as_u64().unwrap_or(0) as usize;
                        let muted = clip["muted"].as_bool().unwrap_or(false);
                        let peaks_file = clip["peaks_file"].as_str().map(|s| s.to_string());
                        let fade_enabled = clip["fade_enabled"].as_bool().unwrap_or(true);
                        let fade_in_samples = clamp_fade_samples(
                            fade_enabled,
                            clip["fade_in_samples"]
                                .as_u64()
                                .unwrap_or(DEFAULT_FADE_SAMPLES as u64)
                                as usize,
                        );
                        let fade_out_samples = clamp_fade_samples(
                            fade_enabled,
                            clip["fade_out_samples"]
                                .as_u64()
                                .unwrap_or(DEFAULT_FADE_SAMPLES as u64)
                                as usize,
                        );

                        if clip_name.trim().is_empty() {
                            warnings.push(format!(
                                "Track '{}' has an audio clip with empty name",
                                name
                            ));
                        }
                        if length == 0 {
                            warnings.push(format!(
                                "Audio clip '{}' on track '{}' has zero length",
                                clip_name, name
                            ));
                        }
                        if clip_name.to_ascii_lowercase().ends_with(".wav") {
                            let wav_path = session_root.join(&clip_name);
                            if !wav_path.exists() {
                                warnings.push(format!(
                                    "Missing WAV file for clip '{}': {}",
                                    clip_name,
                                    wav_path.display()
                                ));
                            } else if !wav_path.is_file() {
                                warnings.push(format!(
                                    "WAV clip path is not a file '{}': {}",
                                    clip_name,
                                    wav_path.display()
                                ));
                            }

                            if let Some(peaks_rel) = peaks_file.as_ref() {
                                let peaks_path = session_root.join(peaks_rel);
                                if Self::peak_cache_is_fresh(&wav_path, &clip_name, &peaks_path) {
                                    let key = Self::audio_clip_key(
                                        &name, &clip_name, start, length, offset,
                                    );
                                    self.pending.pending_peak_file_loads.insert(key, peaks_path);
                                }
                            }
                            if let Some(saved_source_len) = clip
                                .get("source_length_samples")
                                .and_then(Value::as_u64)
                                .map(|v| v as usize)
                                && saved_source_len > 0
                            {
                                let key =
                                    Self::audio_clip_key(&name, &clip_name, start, length, offset);
                                self.pending
                                    .pending_source_lengths
                                    .insert(key, saved_source_len);
                            }
                        }

                        if clip
                            .get("grouped_clips")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|children| !children.is_empty())
                            && let Ok(mut grouped_clip) =
                                serde_json::from_value::<crate::state::AudioClip>(clip.clone())
                        {
                            grouped_clip.ensure_id();
                            restore_actions.push(Action::AddGroupedClip {
                                track_name: name.clone(),
                                kind: Kind::Audio,
                                audio_clip: Some(Box::new(Self::audio_clip_to_data(&grouped_clip))),
                                midi_clip: None,
                            });
                            continue;
                        }

                        let clip_id = clip["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(crate::state::generate_clip_id);
                        restore_actions.push(Action::AddClip {
                            clip_id,
                            name: clip_name,
                            track_name: name.clone(),
                            start,
                            length,
                            offset,
                            input_channel,
                            muted,
                            reversed: false,
                            groove: clip
                                .get("groove")
                                .and_then(|value| serde_json::from_value(value.clone()).ok()),
                            gain_db: 0.0,
                            peaks_file: peaks_file.clone(),
                            kind: Kind::Audio,
                            fade_enabled,
                            fade_in_samples,
                            fade_out_samples,
                            source_name: clip["pitch_correction_source_name"]
                                .as_str()
                                .map(str::to_string),
                            source_offset: clip["pitch_correction_source_offset"]
                                .as_u64()
                                .map(|v| v as usize),
                            source_length: clip["pitch_correction_source_length"]
                                .as_u64()
                                .map(|v| v as usize),
                            preview_name: clip["pitch_correction_preview_name"]
                                .as_str()
                                .map(str::to_string),
                            pitch_correction_points: clip["pitch_correction_points"]
                                .as_array()
                                .map(|points| {
                                    points
                                        .iter()
                                        .map(|point| {
                                            maolan_engine::message::PitchCorrectionPointData {
                                                note_id: point["note_id"].as_u64(),
                                                start_sample: point["start_sample"]
                                                    .as_u64()
                                                    .unwrap_or(0)
                                                    as usize,
                                                length_samples: point["length_samples"]
                                                    .as_u64()
                                                    .unwrap_or(0)
                                                    as usize,
                                                detected_midi_pitch: point["detected_midi_pitch"]
                                                    .as_f64()
                                                    .unwrap_or(0.0)
                                                    as f32,
                                                target_midi_pitch: point["target_midi_pitch"]
                                                    .as_f64()
                                                    .unwrap_or(0.0)
                                                    as f32,
                                                clarity: point["clarity"].as_f64().unwrap_or(0.0)
                                                    as f32,
                                            }
                                        })
                                        .collect()
                                })
                                .unwrap_or_default(),
                            pitch_correction_frame_likeness:
                                clip["pitch_correction_frame_likeness"]
                                    .as_f64()
                                    .map(|v| v as f32),
                            pitch_correction_inertia_ms: clip["pitch_correction_inertia_ms"]
                                .as_u64()
                                .map(|v| v as u16),
                            pitch_correction_formant_compensation:
                                clip["pitch_correction_formant_compensation"].as_bool(),
                            pitch_correction_detector: match clip["pitch_correction_detector"]
                                .as_str()
                            {
                                Some("neural") => {
                                    maolan_engine::message::PitchCorrectionDetector::Neural
                                }
                                Some("basicpitch") => {
                                    maolan_engine::message::PitchCorrectionDetector::BasicPitch
                                }
                                Some("vespa") => {
                                    maolan_engine::message::PitchCorrectionDetector::Vespa
                                }
                                _ => Default::default(),
                            },
                            pitch_correction_mode: match clip["pitch_correction_mode"].as_str() {
                                Some("resynth") => {
                                    maolan_engine::message::PitchCorrectionMode::Resynth
                                }
                                _ => Default::default(),
                            },
                            plugin_graph_json: clip
                                .get("plugin_graph_json")
                                .filter(|value| !value.is_null())
                                .cloned()
                                .or_else(|| {
                                    Some(Self::default_clip_plugin_graph_json(
                                        audio_ins, audio_outs,
                                    ))
                                }),
                        });
                    }
                }

                if let Some(midi_clips) = track["midi"]["clips"].as_array() {
                    for clip in midi_clips {
                        let clip_name = clip["name"].as_str().unwrap_or("").to_string();
                        let start = clip["start"].as_u64().unwrap_or(0) as usize;
                        let length = clip["length"].as_u64().unwrap_or(0) as usize;
                        let offset = clip["offset"].as_u64().unwrap_or(0) as usize;
                        let input_channel = clip["input_channel"].as_u64().unwrap_or(0) as usize;
                        let muted = clip["muted"].as_bool().unwrap_or(false);

                        if clip_name.trim().is_empty() {
                            warnings
                                .push(format!("Track '{}' has a MIDI clip with empty name", name));
                        }
                        if length == 0 {
                            warnings.push(format!(
                                "MIDI clip '{}' on track '{}' has zero length",
                                clip_name, name
                            ));
                        }
                        if clip_name.to_ascii_lowercase().ends_with(".mid")
                            || clip_name.to_ascii_lowercase().ends_with(".midi")
                        {
                            let mid_path = session_root.join(&clip_name);
                            if !mid_path.exists() {
                                warnings.push(format!(
                                    "Missing MIDI file for clip '{}': {}",
                                    clip_name,
                                    mid_path.display()
                                ));
                            } else if !mid_path.is_file() {
                                warnings.push(format!(
                                    "MIDI clip path is not a file '{}': {}",
                                    clip_name,
                                    mid_path.display()
                                ));
                            }
                        }

                        if clip
                            .get("grouped_clips")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|children| !children.is_empty())
                            && let Ok(mut grouped_clip) =
                                serde_json::from_value::<crate::state::MIDIClip>(clip.clone())
                        {
                            grouped_clip.ensure_id();
                            restore_actions.push(Action::AddGroupedClip {
                                track_name: name.clone(),
                                kind: Kind::MIDI,
                                audio_clip: None,
                                midi_clip: Some(Self::midi_clip_to_data(&grouped_clip)),
                            });
                            continue;
                        }

                        let clip_id = clip["id"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or_else(crate::state::generate_clip_id);
                        restore_actions.push(Action::AddClip {
                            clip_id,
                            name: clip_name,
                            track_name: name.clone(),
                            start,
                            length,
                            offset,
                            input_channel,
                            muted,
                            reversed: false,
                            groove: clip
                                .get("groove")
                                .and_then(|value| serde_json::from_value(value.clone()).ok()),
                            gain_db: 0.0,
                            peaks_file: None,
                            kind: Kind::MIDI,
                            fade_enabled: true,
                            fade_in_samples: DEFAULT_FADE_SAMPLES,
                            fade_out_samples: DEFAULT_FADE_SAMPLES,
                            source_name: None,
                            source_offset: None,
                            source_length: None,
                            preview_name: None,
                            pitch_correction_points: vec![],
                            pitch_correction_frame_likeness: None,
                            pitch_correction_inertia_ms: None,
                            pitch_correction_formant_compensation: None,
                            pitch_correction_detector: match clip
                                .get("pitch_correction_detector")
                                .and_then(|v| v.as_str())
                            {
                                Some("neural") => {
                                    maolan_engine::message::PitchCorrectionDetector::Neural
                                }
                                Some("basicpitch") => {
                                    maolan_engine::message::PitchCorrectionDetector::BasicPitch
                                }
                                Some("vespa") => {
                                    maolan_engine::message::PitchCorrectionDetector::Vespa
                                }
                                _ => Default::default(),
                            },
                            pitch_correction_mode: match clip
                                .get("pitch_correction_mode")
                                .and_then(Value::as_str)
                            {
                                Some("resynth") => {
                                    maolan_engine::message::PitchCorrectionMode::Resynth
                                }
                                _ => Default::default(),
                            },
                            plugin_graph_json: None,
                        });
                    }
                }
            }
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "'tracks' is not an array",
            ));
        }
        restore_actions.append(&mut deferred_parent_actions);
        Ok(())
    }
}
