use super::*;

impl Maolan {
    pub(in crate::gui) fn restore_session_settings(
        &mut self,
        session: &Value,
        restore_actions: &mut Vec<Action>,
        warnings: &mut Vec<String>,
    ) -> std::io::Result<()> {
        if let Some(global_ml) = session.get("midi_learn_global").and_then(Value::as_object) {
            if let Ok(binding) =
                serde_json::from_value::<Option<maolan_engine::message::MidiLearnBinding>>(
                    global_ml.get("play_pause").cloned().unwrap_or(Value::Null),
                )
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::PlayPause,
                    binding,
                });
            }
            if let Ok(binding) = serde_json::from_value::<
                Option<maolan_engine::message::MidiLearnBinding>,
            >(global_ml.get("stop").cloned().unwrap_or(Value::Null))
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::Stop,
                    binding,
                });
            }
            if let Ok(binding) =
                serde_json::from_value::<Option<maolan_engine::message::MidiLearnBinding>>(
                    global_ml
                        .get("record_toggle")
                        .cloned()
                        .unwrap_or(Value::Null),
                )
                && binding.is_some()
            {
                restore_actions.push(Action::SetGlobalMidiLearnBinding {
                    target: GlobalMidiLearnTarget::RecordToggle,
                    binding,
                });
            }
        }
        if let Some(session_ml) = session.get("midi_learn_session").and_then(Value::as_object) {
            if let Some(slots) = session_ml.get("slots").and_then(Value::as_object) {
                for (track_name, scenes) in slots {
                    if let Some(scenes) = scenes.as_object() {
                        for (scene_index, binding) in scenes {
                            if let Ok(scene_index) = scene_index.parse::<usize>()
                                && let Ok(Some(binding)) =
                                    serde_json::from_value::<
                                        Option<maolan_engine::message::MidiLearnBinding>,
                                    >(binding.clone())
                            {
                                restore_actions.push(Action::SetSessionMidiLearnBinding {
                                    target: maolan_engine::message::SessionMidiLearnTarget::Slot {
                                        track_name: track_name.clone(),
                                        scene_index,
                                    },
                                    binding: Some(binding),
                                });
                            }
                        }
                    }
                }
            }
            if let Some(scenes) = session_ml.get("scenes").and_then(Value::as_object) {
                for (scene_index, binding) in scenes {
                    if let Ok(scene_index) = scene_index.parse::<usize>()
                        && let Ok(Some(binding)) = serde_json::from_value::<
                            Option<maolan_engine::message::MidiLearnBinding>,
                        >(binding.clone())
                    {
                        restore_actions.push(Action::SetSessionMidiLearnBinding {
                            target: maolan_engine::message::SessionMidiLearnTarget::Scene(
                                scene_index,
                            ),
                            binding: Some(binding),
                        });
                    }
                }
            }
            if let Some(stop_track) = session_ml.get("stop_track").and_then(Value::as_object) {
                for (track_name, binding) in stop_track {
                    if let Ok(Some(binding)) = serde_json::from_value::<
                        Option<maolan_engine::message::MidiLearnBinding>,
                    >(binding.clone())
                    {
                        restore_actions.push(Action::SetSessionMidiLearnBinding {
                            target: maolan_engine::message::SessionMidiLearnTarget::StopTrack(
                                track_name.clone(),
                            ),
                            binding: Some(binding),
                        });
                    }
                }
            }
            if let Some(binding) = session_ml.get("stop_all").cloned()
                && let Ok(Some(binding)) = serde_json::from_value::<
                    Option<maolan_engine::message::MidiLearnBinding>,
                >(binding)
            {
                restore_actions.push(Action::SetSessionMidiLearnBinding {
                    target: maolan_engine::message::SessionMidiLearnTarget::StopAll,
                    binding: Some(binding),
                });
            }
        }
        if let Some(metadata) = session.get("metadata").and_then(Value::as_object) {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session_author = metadata
                .get("author")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.session_album = metadata
                .get("album")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.session_year = metadata
                .get("year")
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
                .or_else(|| {
                    metadata
                        .get("year")
                        .and_then(Value::as_str)
                        .and_then(|s| s.trim().parse::<u64>().ok().map(|v| v.to_string()))
                })
                .unwrap_or_default();
            state.session_track_number = metadata
                .get("track_number")
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
                .or_else(|| {
                    metadata
                        .get("track_number")
                        .and_then(Value::as_str)
                        .and_then(|s| s.trim().parse::<u64>().ok().map(|v| v.to_string()))
                })
                .unwrap_or_default();
            state.session_genre = metadata
                .get("genre")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            state.piano_scale_root = metadata
                .get("scale_root")
                .and_then(Value::as_str)
                .and_then(crate::message::PianoScaleRoot::from_label)
                .unwrap_or(crate::message::PianoScaleRoot::C);
            state.piano_scale = metadata
                .get("scale_mode")
                .and_then(Value::as_str)
                .and_then(crate::message::PianoScale::from_label)
                .unwrap_or(crate::message::PianoScale::Major);
            state.piano_scale_chord_selection =
                crate::message::PianoScaleChordSelection::Scale(state.piano_scale);
        }
        if let Some(export) = session.get("export").and_then(Value::as_object) {
            self.transfer.export_sample_rate_hz = export
                .get("sample_rate_hz")
                .and_then(Value::as_u64)
                .map(|v| v.max(1) as u32)
                .unwrap_or(self.transfer.export_sample_rate_hz);
            self.transfer.export_format_wav = export
                .get("format_wav")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_wav);
            self.transfer.export_format_flac = export
                .get("format_flac")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_flac);
            self.transfer.export_format_mp3 = export
                .get("format_mp3")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_mp3);
            self.transfer.export_format_ogg = export
                .get("format_ogg")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_format_ogg);
            self.transfer.export_bit_depth =
                Self::export_bit_depth_from_json(export.get("bit_depth"));
            self.transfer.export_dither = Self::export_dither_from_json(export.get("dither"));
            self.transfer.export_render_mode =
                Self::export_render_mode_from_json(export.get("render_mode"));
            self.transfer.export_hw_out_ports = export
                .get("hw_out_ports")
                .and_then(Value::as_array)
                .map(|ports| {
                    ports
                        .iter()
                        .filter_map(Value::as_u64)
                        .map(|port| port as usize)
                        .collect()
                })
                .unwrap_or_else(|| TransferState::default_hw_out_ports(&self.state));
            self.transfer.export_realtime_fallback = export
                .get("realtime_fallback")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_realtime_fallback);
            self.transfer.export_normalize = export
                .get("normalize")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_normalize);
            self.transfer.export_normalize_mode =
                Self::export_normalize_mode_from_json(export.get("normalize_mode"));
            self.transfer.export_normalize_dbfs_input = export
                .get("normalize_dbfs_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_dbfs_input)
                .to_string();
            self.transfer.export_normalize_lufs_input = export
                .get("normalize_lufs_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_lufs_input)
                .to_string();
            self.transfer.export_normalize_dbtp_input = export
                .get("normalize_dbtp_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_normalize_dbtp_input)
                .to_string();
            self.transfer.export_normalize_tp_limiter = export
                .get("normalize_tp_limiter")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_normalize_tp_limiter);
            self.transfer.export_master_limiter = export
                .get("master_limiter")
                .and_then(Value::as_bool)
                .unwrap_or(self.transfer.export_master_limiter);
            self.transfer.export_master_limiter_ceiling_input = export
                .get("master_limiter_ceiling_input")
                .and_then(Value::as_str)
                .unwrap_or(&self.transfer.export_master_limiter_ceiling_input)
                .to_string();
        } else {
            self.transfer.export_hw_out_ports = TransferState::default_hw_out_ports(&self.state);
        }
        self.transfer.normalize_hw_out_ports(&self.state);

        let transport = session.get("transport").ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "No 'transport' in session")
        })?;
        let parse_range = |key: &str| -> std::io::Result<Option<(usize, usize)>> {
            let value = transport.get(key).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("No 'transport.{key}' in session"),
                )
            })?;
            if value.is_null() {
                return Ok(None);
            }
            let arr = value.as_array().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' is not an array or null"),
                )
            })?;
            if arr.len() != 2 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' must have exactly 2 items"),
                ));
            }
            let start = arr[0].as_u64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}[0]' is not an unsigned integer"),
                )
            })? as usize;
            let end = arr[1].as_u64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}[1]' is not an unsigned integer"),
                )
            })? as usize;
            if end <= start {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("'transport.{key}' must satisfy end > start"),
                ));
            }
            Ok(Some((start, end)))
        };
        let parse_enabled = |key: &str| -> std::io::Result<bool> {
            transport.get(key).and_then(Value::as_bool).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("No boolean 'transport.{key}' in session"),
                )
            })
        };

        let loaded_loop_range = parse_range("loop_range_samples")?;
        let loaded_session_range = if transport.get("session_range_samples").is_some() {
            parse_range("session_range_samples")?
        } else {
            None
        };
        let loaded_loop_enabled = parse_enabled("loop_enabled")?;
        let loaded_punch_range = parse_range("punch_range_samples")?;
        let loaded_punch_enabled = parse_enabled("punch_enabled")?;
        // Sessions saved before the metronome toggle existed in the transport
        // section have no such key; default to off.
        let loaded_metronome_enabled = transport
            .get("metronome_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let loaded_sample_rate_hz = transport
            .get("sample_rate_hz")
            .and_then(Value::as_i64)
            .map(|v| v.max(1) as i32);
        let loaded_period_frames = transport
            .get("period_frames")
            .and_then(Value::as_u64)
            .map(|v| v.max(1) as usize);

        self.transport.loop_range_samples = loaded_loop_range;
        self.transport.session_range_samples = loaded_session_range;
        self.transport.loop_enabled = loaded_loop_enabled;
        self.transport.punch_range_samples = loaded_punch_range;
        self.transport.punch_enabled = loaded_punch_enabled;
        self.transport.metronome_enabled = loaded_metronome_enabled;
        if let Some(v) = loaded_period_frames {
            self.state
                .write()
                .expect("state lock poisoned")
                .oss_period_frames = v;
        }
        let loaded_hw_out_level = transport
            .get("hw_out_level")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-90.0, 20.0))
            .unwrap_or(0.0);
        let loaded_hw_out_balance = transport
            .get("hw_out_balance")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .map(|v| (v as f32).clamp(-1.0, 1.0))
            .unwrap_or(0.0);

        restore_actions.push(Action::SetLoopRange(loaded_loop_range));
        restore_actions.push(Action::SetLoopEnabled(loaded_loop_enabled));
        restore_actions.push(Action::SetPunchRange(loaded_punch_range));
        restore_actions.push(Action::SetPunchEnabled(loaded_punch_enabled));
        restore_actions.push(Action::SetMetronomeEnabled(loaded_metronome_enabled));
        restore_actions.push(Action::TrackLevel(
            "hw:out".to_string(),
            loaded_hw_out_level,
        ));
        restore_actions.push(Action::TrackBalance(
            "hw:out".to_string(),
            loaded_hw_out_balance,
        ));

        if let Some(session_rate_hz) = loaded_sample_rate_hz {
            let (hw_loaded, hw_rate_hz) = {
                let st = self.state.read().expect("state lock poisoned");
                (st.hw_loaded, st.hw_sample_rate_hz.max(1))
            };
            if hw_loaded && hw_rate_hz != session_rate_hz {
                warnings.push(format!(
                    "Session sample rate is {} Hz, hardware is {} Hz",
                    session_rate_hz, hw_rate_hz
                ));
            }
        }

        let loaded_tempo = transport
            .get("tempo")
            .and_then(Value::as_f64)
            .unwrap_or(120.0) as f32;
        let loaded_num = transport
            .get("time_signature_num")
            .and_then(Value::as_u64)
            .map(|n| n.clamp(1, 16) as u8)
            .unwrap_or(4);
        let loaded_denom = match transport
            .get("time_signature_denom")
            .and_then(Value::as_u64)
            .unwrap_or(4)
        {
            2 => 2,
            4 => 4,
            8 => 8,
            16 => 16,
            _ => 4,
        };
        let loaded_musical_key = Self::musical_key_from_json(transport.get("musical_key"));
        let mut loaded_tempo_points = transport
            .get("tempo_points")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let sample = entry.get("sample")?.as_u64()? as usize;
                        let bpm = entry.get("bpm")?.as_f64()? as f32;
                        Some(crate::state::TempoPoint {
                            sample,
                            bpm: bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM),
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut loaded_time_signature_points = transport
            .get("time_signature_points")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let sample = entry.get("sample")?.as_u64()? as usize;
                        let numerator = entry.get("numerator")?.as_u64()?.clamp(1, 16) as u8;
                        let denominator = match entry.get("denominator")?.as_u64()? {
                            2 => 2,
                            4 => 4,
                            8 => 8,
                            16 => 16,
                            _ => return None,
                        };
                        Some(crate::state::TimeSignaturePoint {
                            sample,
                            numerator,
                            denominator,
                        })
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if loaded_tempo_points.is_empty() {
            loaded_tempo_points.push(crate::state::TempoPoint {
                sample: 0,
                bpm: loaded_tempo,
            });
        }
        if loaded_time_signature_points.is_empty() {
            loaded_time_signature_points.push(crate::state::TimeSignaturePoint {
                sample: 0,
                numerator: loaded_num,
                denominator: loaded_denom,
            });
        }
        loaded_tempo_points.sort_unstable_by_key(|p| p.sample);
        loaded_time_signature_points.sort_unstable_by_key(|p| p.sample);
        if loaded_tempo_points
            .first()
            .is_some_and(|first| first.sample != 0)
        {
            loaded_tempo_points.insert(
                0,
                crate::state::TempoPoint {
                    sample: 0,
                    bpm: loaded_tempo,
                },
            );
        }
        if loaded_time_signature_points
            .first()
            .is_some_and(|first| first.sample != 0)
        {
            loaded_time_signature_points.insert(
                0,
                crate::state::TimeSignaturePoint {
                    sample: 0,
                    numerator: loaded_num,
                    denominator: loaded_denom,
                },
            );
        }
        self.timing.tempo_input = format!("{:.2}", loaded_tempo);
        self.timing.time_signature_num_input = loaded_num.to_string();
        self.timing.time_signature_denom_input = loaded_denom.to_string();
        self.timing.last_sent_tempo_bpm = Some(loaded_tempo as f64);
        self.timing.last_sent_time_signature = Some((loaded_num as u16, loaded_denom as u16));
        restore_actions.push(Action::SetTempo(loaded_tempo as f64));
        restore_actions.push(Action::SetTimeSignature {
            numerator: loaded_num as u16,
            denominator: loaded_denom as u16,
        });
        restore_actions.push(Action::SetTempoMap {
            tempo_points: loaded_tempo_points
                .iter()
                .map(|p| maolan_engine::message::TempoPoint {
                    sample: p.sample,
                    bpm: p.bpm as f64,
                })
                .collect(),
            time_signature_points: loaded_time_signature_points
                .iter()
                .map(|p| maolan_engine::message::TimeSignaturePoint {
                    sample: p.sample,
                    numerator: p.numerator as u16,
                    denominator: p.denominator as u16,
                })
                .collect(),
        });
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.tempo = loaded_tempo;
            state.time_signature_num = loaded_num;
            state.time_signature_denom = loaded_denom;
            state.musical_key = loaded_musical_key;
            state.tempo_points = loaded_tempo_points;
            state.time_signature_points = loaded_time_signature_points;
            state.hw_out_level = loaded_hw_out_level;
            state.hw_out_balance = loaded_hw_out_balance;
        }

        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.pending_track_positions.clear();
            state.pending_track_heights.clear();
            state.pending_track_folder_state.clear();
            state.pending_track_automation.clear();

            let tracks_width = session["ui"]["tracks_width"].as_f64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No 'ui.tracks_width' in session",
                )
            })?;
            let mixer_height = session["ui"]["mixer_height"].as_f64().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "No 'ui.mixer_height' in session",
                )
            })?;
            state.tracks_width = Length::Fixed(tracks_width as f32);
            state.mixer_height = Length::Fixed(mixer_height as f32);
        }
        self.ui.zoom_visible_bars = session["ui"]["zoom_visible_bars"]
            .as_f64()
            .map(|zoom| {
                (zoom as f32).clamp(
                    crate::gui::MIN_ZOOM_VISIBLE_BARS,
                    crate::gui::MAX_ZOOM_VISIBLE_BARS,
                )
            })
            .unwrap_or(self.ui.zoom_visible_bars);
        if let Some(_mode) = session["ui"]["snap_mode"].as_str()
            && let Ok(mode) = serde_json::from_value::<crate::message::SnapMode>(
                session["ui"]["snap_mode"].clone(),
            )
        {
            self.timing.snap_mode = mode;
        }
        if let Some(_mode) = session["ui"]["midi_snap_mode"].as_str()
            && let Ok(mode) = serde_json::from_value::<crate::message::SnapMode>(
                session["ui"]["midi_snap_mode"].clone(),
            )
        {
            self.timing.midi_snap_mode = mode;
        }
        if let Some(modulators) = session.get("modulators") {
            self.modulators =
                serde_json::from_value::<Vec<crate::state::Modulator>>(modulators.clone())
                    .unwrap_or_default();
        }
        {
            let unused_audio: Vec<crate::state::AudioClip> = session
                .get("unused_audio_clips")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let unused_midi: Vec<crate::state::MIDIClip> = session
                .get("unused_midi_clips")
                .and_then(|value| serde_json::from_value(value.clone()).ok())
                .unwrap_or_default();
            let mut state = self.state.write().expect("state lock poisoned");
            state.unused_audio_clips = unused_audio;
            state.unused_midi_clips = unused_midi;
        }
        Ok(())
    }
}
