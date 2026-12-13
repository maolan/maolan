use super::*;

impl Maolan {
    pub(in crate::gui) fn load(&mut self, path: String) -> std::io::Result<Task<Message>> {
        let restore_actions = self.load_restore_actions(path)?;
        // Hide the editable session before the asynchronous sender starts.
        // Only the engine's EndSessionRestore response makes it ready.
        self.session_ops.session_restore_in_progress = true;
        Ok(Self::restore_actions_task(restore_actions))
    }

    pub(in crate::gui) fn load_restore_actions(
        &mut self,
        path: String,
    ) -> std::io::Result<Vec<Action>> {
        let load_start = Instant::now();
        let shared_restore_actions = crate::session_restore::load_session_restore_actions(
            &PathBuf::from(path.clone()),
            &self.session_branch,
        )
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        tracing::debug!(
            path = %path,
            actions = shared_restore_actions.len(),
            "shared session restore action builder completed"
        );
        let mut restore_actions: Vec<Action> = vec![
            Action::BeginSessionRestore,
            Action::SetSessionPath(path.clone()),
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::PlayPause,
                binding: None,
            },
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::Stop,
                binding: None,
            },
            Action::SetGlobalMidiLearnBinding {
                target: GlobalMidiLearnTarget::RecordToggle,
                binding: None,
            },
        ];
        let mut frozen_tracks: Vec<String> = Vec::new();

        let mut warnings: Vec<String> = Vec::new();
        let session_root = PathBuf::from(path.clone());
        self.pending.pending_peak_file_loads.clear();
        self.pending.pending_peak_rebuilds.clear();
        self.transport.midi_clip_previews.clear();
        self.pending.pending_midi_clip_previews.clear();
        self.pending.pending_track_freeze_restore.clear();
        self.pending.pending_track_midi_editor_view_mode.clear();
        self.pending.pending_track_freeze_bounce.clear();
        let existing_tracks: Vec<String> = self
            .state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .map(|t| t.name.clone())
            .collect();
        for name in existing_tracks {
            restore_actions.push(Action::RemoveTrack(name));
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.connections.clear();
            state.selected.clear();
            state.selected_clips.clear();
            state.connection_view_selection = ConnectionViewSelection::None;
            state.clap_plugins_by_track.clear();
            state.clap_states_by_track.clear();
            state.vst3_states_by_track.clear();
            #[cfg(target_os = "macos")]
            state.au_states_by_track.clear();
            state.global_midi_learn_play_pause = None;
            state.global_midi_learn_stop = None;
            state.global_midi_learn_record_toggle = None;
            state.session_author.clear();
            state.session_album.clear();
            state.session_year.clear();
            state.session_track_number.clear();
            state.session_genre.clear();
            state.piano_scale_root = crate::message::PianoScaleRoot::C;
            state.piano_scale = crate::message::PianoScale::Major;
            state.piano_scale_chord_selection =
                crate::message::PianoScaleChordSelection::Scale(crate::message::PianoScale::Major);
            state.plugin_graphs_by_track.clear();
            state.connectable_connections_by_track.clear();
        }
        let filename = format!("{}.json", self.session_branch);
        let mut p = PathBuf::from(path.clone());
        p.push(&filename);
        let file = File::open(&p)?;
        let reader = BufReader::new(file);
        let session: Value = serde_json::from_reader(reader)?;
        let loaded_jack_routing = session
            .get("jack_routing")
            .filter(|value| !value.is_null())
            .and_then(|value| {
                serde_json::from_value::<maolan_engine::message::JackGraphInfo>(value.clone()).ok()
            });
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.jack_session_routing = loaded_jack_routing.clone();
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.iodelay_section = session
                .get("iodelay")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            state.iodelay_report = None;
            if !state.iodelay_section["enabled"].as_bool().unwrap_or(false)
                && let Some(connections) = session.get("connections").and_then(Value::as_array)
            {
                state.connections.extend(
                    connections
                        .iter()
                        .filter_map(|connection| {
                            serde_json::from_value::<crate::state::Connection>(connection.clone())
                                .ok()
                        })
                        .filter(|connection| {
                            connection.from_track == crate::state::IO_DELAY_ID
                                || connection.to_track == crate::state::IO_DELAY_ID
                        }),
                );
            }
        }
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session = session
                .get("session_matrix")
                .and_then(|matrix| {
                    serde_json::from_value::<crate::state::SessionMatrix>(matrix.clone()).ok()
                })
                .unwrap_or_default();
        }
        // Drop any session slots, selected slots, or session MIDI-learn bindings
        // that refer to tracks which no longer exist.
        {
            let track_names: std::collections::HashSet<String> = {
                let state = self.state.read().expect("state lock poisoned");
                state.tracks.iter().map(|t| t.name.clone()).collect()
            };
            let mut state = self.state.write().expect("state lock poisoned");
            state
                .session
                .slots
                .retain(|name, _| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .selected_slots
                .retain(|(name, _)| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .session_midi_learn_slots
                .retain(|(name, _), _| name != METRONOME_TRACK_ID && track_names.contains(name));
            state
                .session_midi_learn_stop_track
                .retain(|name, _| name != METRONOME_TRACK_ID && track_names.contains(name));
        }
        self.restore_saved_graphs(&session);
        self.restore_session_settings(&session, &mut restore_actions, &mut warnings)?;
        self.restore_session_tracks(
            &session,
            &session_root,
            &mut restore_actions,
            &mut warnings,
            &mut frozen_tracks,
        )?;
        self.restore_session_connections(
            &session,
            &loaded_jack_routing,
            &session_root,
            &mut restore_actions,
            &mut warnings,
        );
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.selected_slots.clear();
            state.selected_scene = None;
            state.slot_runtimes.clear();
            let track_names: Vec<String> = state.tracks.iter().map(|t| t.name.clone()).collect();
            for track_name in track_names {
                state.session.ensure_track_slots(&track_name);
            }
        }
        {
            let state = self.state.read().expect("state lock poisoned");
            for (track_name, slots) in &state.session.slots {
                for (scene_index, slot) in slots.iter().enumerate() {
                    if let Some(clip_ref) = slot.clip.as_ref() {
                        restore_actions.push(Action::TrackSetSessionSlot {
                            track_name: track_name.clone(),
                            scene_index,
                            clip_id: Some(clip_ref.clip_id.clone()),
                        });
                        restore_actions.push(Action::TrackSetSessionSlotGroove {
                            track_name: track_name.clone(),
                            scene_index,
                            groove: clip_ref.groove.clone(),
                        });
                    }
                    // Marks are synced for clipless slots as well: a stop or
                    // play mark without a clip still drives scene switches.
                    restore_actions.push(Action::TrackSetSessionSlotPlayEnabled {
                        track_name: track_name.clone(),
                        scene_index,
                        enabled: slot.play_stop_icon == Some(true),
                    });
                    restore_actions.push(Action::TrackSetSessionSlotStopEnabled {
                        track_name: track_name.clone(),
                        scene_index,
                        enabled: slot.play_stop_icon == Some(false),
                    });
                }
            }
        }
        if warnings.is_empty() {
            self.state.write().expect("state lock poisoned").message = "Session loaded".to_string();
        } else {
            let shown = warnings.len().min(8);
            let mut msg = format!("Session loaded with {} warning(s):", warnings.len());
            for warning in warnings.iter().take(shown) {
                msg.push_str("\n- ");
                msg.push_str(warning);
            }
            if warnings.len() > shown {
                msg.push_str(&format!("\n- ... and {} more", warnings.len() - shown));
            }
            self.state.write().expect("state lock poisoned").message = msg;
        }
        for track_name in frozen_tracks {
            restore_actions.push(Action::TrackSetFrozen {
                track_name,
                frozen: true,
            });
        }
        let engine_modulators: Vec<maolan_engine::modulator::Modulator> =
            self.modulators.iter().map(Into::into).collect();
        restore_actions.push(Action::SetModulators(engine_modulators));
        {
            let state = self.state.read().expect("state lock poisoned");
            restore_actions.push(Action::SetUnusedClips {
                audio: state
                    .unused_audio_clips
                    .iter()
                    .map(Self::audio_clip_to_data)
                    .collect(),
                midi: state
                    .unused_midi_clips
                    .iter()
                    .map(Self::midi_clip_to_data)
                    .collect(),
            });
        }
        restore_actions.push(Action::EndSessionRestore);
        tracing::info!(
            path = %path,
            elapsed_ms = load_start.elapsed().as_millis(),
            actions = restore_actions.len(),
            "session load prepared restore actions"
        );
        Ok(restore_actions)
    }
}
