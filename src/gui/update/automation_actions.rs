use super::*;

impl Maolan {
    pub(in crate::gui) fn midi_mappings_path(&self) -> Option<std::path::PathBuf> {
        self.session_dir
            .as_ref()
            .map(|root| root.join("midi_mappings.json"))
    }

    pub(in crate::gui) fn export_midi_mappings_file(&self) -> Result<std::path::PathBuf, String> {
        let Some(path) = self.midi_mappings_path() else {
            return Err("Export MIDI mappings requires an opened/saved session".to_string());
        };
        let state = self.state.read().expect("state lock poisoned");
        let mut tracks = HashMap::<String, MidiMappingsTrackFile>::new();
        for track in &state.tracks {
            tracks.insert(
                track.name.clone(),
                MidiMappingsTrackFile {
                    volume: track.midi_learn_volume.clone(),
                    balance: track.midi_learn_balance.clone(),
                    mute: track.midi_learn_mute.clone(),
                    solo: track.midi_learn_solo.clone(),
                    arm: track.midi_learn_arm.clone(),
                    input_monitor: track.midi_learn_input_monitor.clone(),
                    disk_monitor: track.midi_learn_disk_monitor.clone(),
                },
            );
        }
        let mut session_slots =
            HashMap::<String, HashMap<usize, maolan_engine::message::MidiLearnBinding>>::new();
        for ((track_name, scene_index), binding) in &state.session_midi_learn_slots {
            session_slots
                .entry(track_name.clone())
                .or_default()
                .insert(*scene_index, binding.clone());
        }
        let file = MidiMappingsFile {
            global: MidiMappingsGlobalFile {
                play_pause: state.global_midi_learn_play_pause.clone(),
                stop: state.global_midi_learn_stop.clone(),
                record_toggle: state.global_midi_learn_record_toggle.clone(),
            },
            tracks,
            session_slots,
            session_scenes: state.session_midi_learn_scenes.clone(),
            session_stop_track: state.session_midi_learn_stop_track.clone(),
            session_stop_all: state.session_midi_learn_stop_all.clone(),
        };
        let f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(f, &file).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub(in crate::gui) fn import_midi_mappings_actions(&self) -> Result<Vec<Action>, String> {
        let Some(path) = self.midi_mappings_path() else {
            return Err("Import MIDI mappings requires an opened/saved session".to_string());
        };
        let f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let file: MidiMappingsFile = serde_json::from_reader(f).map_err(|e| e.to_string())?;
        let state = self.state.read().expect("state lock poisoned");
        let mut actions = Vec::<Action>::new();
        actions.push(Action::SetGlobalMidiLearnBinding {
            target: maolan_engine::message::GlobalMidiLearnTarget::PlayPause,
            binding: None,
        });
        actions.push(Action::SetGlobalMidiLearnBinding {
            target: maolan_engine::message::GlobalMidiLearnTarget::Stop,
            binding: None,
        });
        actions.push(Action::SetGlobalMidiLearnBinding {
            target: maolan_engine::message::GlobalMidiLearnTarget::RecordToggle,
            binding: None,
        });
        for track in &state.tracks {
            let name = track.name.clone();
            for target in [
                maolan_engine::message::TrackMidiLearnTarget::Volume,
                maolan_engine::message::TrackMidiLearnTarget::Balance,
                maolan_engine::message::TrackMidiLearnTarget::Mute,
                maolan_engine::message::TrackMidiLearnTarget::Solo,
                maolan_engine::message::TrackMidiLearnTarget::Arm,
                maolan_engine::message::TrackMidiLearnTarget::InputMonitor,
                maolan_engine::message::TrackMidiLearnTarget::DiskMonitor,
            ] {
                actions.push(Action::TrackSetMidiLearnBinding {
                    track_name: name.clone(),
                    target,
                    binding: None,
                });
            }
        }
        if file.global.play_pause.is_some() {
            actions.push(Action::SetGlobalMidiLearnBinding {
                target: maolan_engine::message::GlobalMidiLearnTarget::PlayPause,
                binding: file.global.play_pause,
            });
        }
        if file.global.stop.is_some() {
            actions.push(Action::SetGlobalMidiLearnBinding {
                target: maolan_engine::message::GlobalMidiLearnTarget::Stop,
                binding: file.global.stop,
            });
        }
        if file.global.record_toggle.is_some() {
            actions.push(Action::SetGlobalMidiLearnBinding {
                target: maolan_engine::message::GlobalMidiLearnTarget::RecordToggle,
                binding: file.global.record_toggle,
            });
        }
        for (track_name, mapping) in file.tracks {
            if !state.tracks.iter().any(|t| t.name == track_name) {
                continue;
            }
            let mut push_if_some =
                |target: maolan_engine::message::TrackMidiLearnTarget,
                 binding: Option<maolan_engine::message::MidiLearnBinding>| {
                    if binding.is_some() {
                        actions.push(Action::TrackSetMidiLearnBinding {
                            track_name: track_name.clone(),
                            target,
                            binding,
                        });
                    }
                };
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::Volume,
                mapping.volume,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::Balance,
                mapping.balance,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::Mute,
                mapping.mute,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::Solo,
                mapping.solo,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::Arm,
                mapping.arm,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::InputMonitor,
                mapping.input_monitor,
            );
            push_if_some(
                maolan_engine::message::TrackMidiLearnTarget::DiskMonitor,
                mapping.disk_monitor,
            );
        }
        for (track_name, slots) in file.session_slots {
            if !state.tracks.iter().any(|t| t.name == track_name) {
                continue;
            }
            for (scene_index, binding) in slots {
                actions.push(Action::SetSessionMidiLearnBinding {
                    target: maolan_engine::message::SessionMidiLearnTarget::Slot {
                        track_name: track_name.clone(),
                        scene_index,
                    },
                    binding: Some(binding),
                });
            }
        }
        for (scene_index, binding) in file.session_scenes {
            actions.push(Action::SetSessionMidiLearnBinding {
                target: maolan_engine::message::SessionMidiLearnTarget::Scene(scene_index),
                binding: Some(binding),
            });
        }
        for (track_name, binding) in file.session_stop_track {
            if !state.tracks.iter().any(|t| t.name == track_name) {
                continue;
            }
            actions.push(Action::SetSessionMidiLearnBinding {
                target: maolan_engine::message::SessionMidiLearnTarget::StopTrack(track_name),
                binding: Some(binding),
            });
        }
        if let Some(binding) = file.session_stop_all {
            actions.push(Action::SetSessionMidiLearnBinding {
                target: maolan_engine::message::SessionMidiLearnTarget::StopAll,
                binding: Some(binding),
            });
        }
        Ok(actions)
    }

    pub(in crate::gui) fn update_visible_controller_value(
        &mut self,
        track_name: &str,
        instance_id: usize,
        param_id: u32,
        value: f32,
    ) {
        let mut state = self.state.write().expect("state lock poisoned");
        if let Some(controller) = state
            .plugin_graph_visible_controllers
            .get_mut(track_name)
            .and_then(|m| m.get_mut(&instance_id))
            .and_then(|cs| cs.iter_mut().find(|c| c.param_id == param_id))
        {
            controller.value = value;
        }
    }

    pub(in crate::gui) fn maybe_record_automation_from_request(&mut self, action: &Action) {
        match action {
            Action::TrackLevel(track_name, level) if track_name != "hw:out" => {
                let normalized = ((*level + 90.0) / 110.0).clamp(0.0, 1.0);
                self.transport.record_automation_point(
                    &self.state,
                    track_name,
                    TrackAutomationTarget::Volume,
                    normalized,
                );
                self.record_manual_override(track_name, TrackAutomationTarget::Volume, normalized);
            }
            Action::TrackBalance(track_name, balance) if track_name != "hw:out" => {
                let normalized = ((*balance + 1.0) * 0.5).clamp(0.0, 1.0);
                self.transport.record_automation_point(
                    &self.state,
                    track_name,
                    TrackAutomationTarget::Balance,
                    normalized,
                );
                self.record_manual_override(track_name, TrackAutomationTarget::Balance, normalized);
            }
            Action::TrackSetVst3Parameter {
                track_name,
                instance_id,
                param_id,
                value,
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                let normalized = (*value).clamp(0.0, 1.0);
                let (min, max) = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .plugin_parameters_by_track
                        .get(track_name)
                        .and_then(|p| p.get(instance_id))
                        .and_then(|params| params.iter().find(|p| p.param_id == *param_id))
                        .map(|p| (p.min as f32, p.max as f32))
                        .unwrap_or((0.0, 1.0))
                };
                let actual = min + normalized * (max - min);
                self.update_visible_controller_value(track_name, *instance_id, *param_id, actual);
                self.transport.record_automation_point(
                    &self.state,
                    track_name,
                    TrackAutomationTarget::Vst3Parameter {
                        instance_id: *instance_id,
                        param_id: *param_id,
                    },
                    normalized,
                );
                self.record_manual_override(
                    track_name,
                    TrackAutomationTarget::Vst3Parameter {
                        instance_id: *instance_id,
                        param_id: *param_id,
                    },
                    normalized,
                );
            }
            #[cfg(target_os = "macos")]
            Action::TrackSetAuParameter {
                track_name,
                instance_id,
                param_index,
                value,
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                let normalized = (*value).clamp(0.0, 1.0);
                let (min, max) = {
                    let state = self.state.read().expect("state lock poisoned");
                    state
                        .plugin_parameters_by_track
                        .get(track_name)
                        .and_then(|p| p.get(instance_id))
                        .and_then(|params| params.iter().find(|p| p.param_id == *param_index))
                        .map(|p| (p.min as f32, p.max as f32))
                        .unwrap_or((0.0, 1.0))
                };
                let actual = min + normalized * (max - min);
                self.update_visible_controller_value(
                    track_name,
                    *instance_id,
                    *param_index,
                    actual,
                );
                self.transport.record_automation_point(
                    &self.state,
                    track_name,
                    TrackAutomationTarget::AuParameter {
                        instance_id: *instance_id,
                        param_index: *param_index,
                    },
                    normalized,
                );
                self.record_manual_override(
                    track_name,
                    TrackAutomationTarget::AuParameter {
                        instance_id: *instance_id,
                        param_index: *param_index,
                    },
                    normalized,
                );
            }
            Action::TrackSetClapParameter {
                track_name,
                instance_id,
                param_id,
                value,
            }
            | Action::TrackSetClapParameterAt {
                track_name,
                instance_id,
                param_id,
                value,
                ..
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                self.update_visible_controller_value(
                    track_name,
                    *instance_id,
                    *param_id,
                    *value as f32,
                );
                if let Some(TrackAutomationTarget::ClapParameter { min, max, .. }) =
                    self.find_clap_target(track_name, *instance_id, *param_id)
                {
                    let span = (max - min).abs();
                    let normalized = if span <= f64::EPSILON {
                        0.0
                    } else {
                        ((*value - min) / (max - min)).clamp(0.0, 1.0)
                    } as f32;
                    self.transport.record_automation_point(
                        &self.state,
                        track_name,
                        TrackAutomationTarget::ClapParameter {
                            instance_id: *instance_id,
                            param_id: *param_id,
                            min,
                            max,
                        },
                        normalized,
                    );
                    self.record_manual_override(
                        track_name,
                        TrackAutomationTarget::ClapParameter {
                            instance_id: *instance_id,
                            param_id: *param_id,
                            min,
                            max,
                        },
                        normalized,
                    );
                }
            }
            Action::TrackBeginClapParameterEdit {
                track_name,
                instance_id,
                param_id,
                ..
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                self.begin_touch_gesture(
                    track_name,
                    AutomationWriteKey::Clap {
                        instance_id: *instance_id,
                        param_id: *param_id,
                    },
                );
            }
            Action::TrackEndClapParameterEdit {
                track_name,
                instance_id,
                param_id,
                ..
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                self.automation.end_touch_gesture(
                    track_name,
                    AutomationWriteKey::Clap {
                        instance_id: *instance_id,
                        param_id: *param_id,
                    },
                );
            }
            #[cfg(unix)]
            Action::TrackSetLv2ControlValue {
                track_name,
                instance_id,
                index,
                value,
            } => {
                if self.is_track_frozen(track_name) {
                    return;
                }
                self.update_visible_controller_value(track_name, *instance_id, *index, *value);
                if let Some(TrackAutomationTarget::Lv2Parameter { min, max, .. }) =
                    self.find_lv2_target(track_name, *instance_id, *index)
                {
                    let span = (max - min).abs();
                    let normalized = if span <= f32::EPSILON {
                        0.0
                    } else {
                        ((*value - min) / (max - min)).clamp(0.0, 1.0)
                    };
                    self.transport.record_automation_point(
                        &self.state,
                        track_name,
                        TrackAutomationTarget::Lv2Parameter {
                            instance_id: *instance_id,
                            index: *index,
                            min,
                            max,
                        },
                        normalized,
                    );
                    self.record_manual_override(
                        track_name,
                        TrackAutomationTarget::Lv2Parameter {
                            instance_id: *instance_id,
                            index: *index,
                            min,
                            max,
                        },
                        normalized,
                    );
                }
            }
            _ => {}
        }
    }
}
