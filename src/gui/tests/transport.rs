use super::*;

#[test]
fn core_toggle_transport_requires_loaded_hw() {
    let mut app = Maolan::default();
    app.state.write().expect("state lock poisoned").hw_loaded = false;

    let _ = app.update(Message::ToggleTransport);

    assert!(!app.transport.playing);
    assert!(!app.transport.paused);
}

#[test]
fn core_toggle_transport_stops_active_playback_and_clears_preview() {
    let mut app = Maolan {
        transport: TransportUiState {
            playing: true,
            paused: false,
            ..Default::default()
        },
        rec: RecordingPreviewState {
            recording_preview_start_sample: Some(12),
            recording_preview_sample: Some(24),
            ..Default::default()
        },
        ..Maolan::default()
    };
    app.state.write().expect("state lock poisoned").hw_loaded = true;
    app.automation
        .track_automation_runtime
        .insert("Track".to_string(), TrackAutomationRuntime::default());
    app.automation
        .touch_automation_overrides
        .insert("Track".to_string(), HashMap::new());
    app.automation
        .touch_active_keys
        .insert("Track".to_string(), HashSet::new());
    app.automation
        .latch_automation_overrides
        .insert("Track".to_string(), HashMap::new());

    let _ = app.update(Message::ToggleTransport);

    assert!(!app.transport.playing);
    assert!(!app.transport.paused);
    assert!(app.rec.recording_preview_start_sample.is_none());
    assert!(app.automation.track_automation_runtime.is_empty());
    assert!(app.automation.touch_automation_overrides.is_empty());
    assert!(app.automation.touch_active_keys.is_empty());
    assert!(app.automation.latch_automation_overrides.is_empty());
}

#[test]
fn toggle_transport_stop_after_recording_disarms_record_toggle() {
    let mut app = Maolan {
        transport: TransportUiState {
            record_armed: true,
            playing: true,
            ..Default::default()
        },
        ..Maolan::default()
    };
    app.state.write().expect("state lock poisoned").hw_loaded = true;

    let _ = app.update(Message::ToggleTransport);

    assert!(!app.transport.playing);
    assert!(
        !app.transport.record_armed,
        "the Space play/stop toggle disarms after a recording, like the stop button"
    );
}

#[test]
fn core_toggle_transport_starts_preview_when_record_armed() {
    let mut app = Maolan {
        transport: TransportUiState {
            record_armed: true,
            transport_samples: 128.0,
            ..Default::default()
        },
        ..Maolan::default()
    };
    app.state.write().expect("state lock poisoned").hw_loaded = true;

    let _ = app.update(Message::ToggleTransport);

    assert!(app.transport.playing);
    assert!(!app.transport.paused);
    assert_eq!(app.rec.recording_preview_start_sample, Some(128));
    assert_eq!(app.rec.recording_preview_sample, Some(128));
}

#[test]
fn session_restore_blocks_play_until_engine_acknowledges_completion() {
    let mut app = Maolan::default();
    app.state.write().expect("state lock poisoned").hw_loaded = true;
    app.session_ops.session_restore_in_progress = true;
    for message in [
        Message::TransportPlay,
        Message::ToggleTransport,
        Message::TransportPause,
    ] {
        let _ = app.update(message);
        assert!(!app.transport.playing);
        assert!(!app.transport.live_session_playing);
    }
    let _ = app.update(Message::SessionRestoreSendFinished(Ok(())));
    assert!(app.session_ops.session_restore_in_progress);
    let _ = app.update(Message::Response(Ok(Action::EndSessionRestore)));
    assert!(!app.session_ops.session_restore_in_progress);
    let _ = app.update(Message::TransportPlay);
    assert!(app.transport.playing);
}

#[test]
fn session_restore_preserves_saved_track_order_across_reloads() {
    let mut app = Maolan::default();
    let saved_order = ["Drums", "Bass", "Vocals"];
    for _ in 0..3 {
        let _ = app.update(Message::Response(Ok(Action::BeginSessionRestore)));
        for name in saved_order {
            let _ = app.update(Message::Response(Ok(Action::RemoveTrack(name.into()))));
        }
        for name in saved_order {
            let _ = app.update(Message::Response(Ok(Action::AddTrack {
                name: name.into(),
                audio_ins: 1,
                audio_outs: 1,
                midi_ins: 0,
                midi_outs: 0,
                folder: false,
                mixosc_addr: None,
            })));
        }
        let _ = app.update(Message::Response(Ok(Action::EndSessionRestore)));
        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(
            state
                .tracks
                .iter()
                .map(|track| track.name.as_str())
                .collect::<Vec<_>>(),
            saved_order
        );
        assert!(state.undo_track_indices.is_empty());
    }
}

#[test]
fn session_restore_send_failure_leaves_loading_view() {
    let mut app = Maolan::default();
    app.session_ops.session_restore_in_progress = true;
    let _ = app.update(Message::SessionRestoreSendFinished(Err(
        "disconnected".into()
    )));
    assert!(!app.session_ops.session_restore_in_progress);
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .message
            .contains("disconnected")
    );
}

#[test]
fn transport_play_in_session_view_starts_even_when_scene_is_empty() {
    let mut app = Maolan::default();
    app.state.write().expect("state lock poisoned").view = crate::state::View::Session;

    let _ = app.update(Message::TransportPlay);

    assert!(app.transport.live_session_playing);
}

#[test]
fn session_scene_pressed_selects_scene_while_live_playing() {
    let mut app = Maolan {
        transport: TransportUiState {
            live_session_playing: true,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::SessionScenePressed(0));
    assert_eq!(
        app.state
            .read()
            .expect("state lock poisoned")
            .selected_scene,
        Some(0)
    );

    // Pressing the selected scene again keeps the selection (the engine
    // re-triggers it at the end of the current pass).
    let _ = app.update(Message::SessionScenePressed(0));
    assert_eq!(
        app.state
            .read()
            .expect("state lock poisoned")
            .selected_scene,
        Some(0)
    );
}

#[test]
fn session_scene_pressed_while_stopped_selects_scene() {
    let mut app = Maolan::default();
    // The default session has one scene; add a second so index 1 exists.
    app.state
        .write()
        .expect("state lock poisoned")
        .session
        .add_scene();

    let _ = app.update(Message::SessionScenePressed(1));
    assert_eq!(
        app.state
            .read()
            .expect("state lock poisoned")
            .selected_scene,
        Some(1)
    );

    let _ = app.update(Message::SessionScenePressed(0));
    assert_eq!(
        app.state
            .read()
            .expect("state lock poisoned")
            .selected_scene,
        Some(0)
    );
}

#[test]
fn transport_play_in_session_view_starts_selected_scene() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.view = crate::state::View::Session;
        state.session.add_scene();
        state.tracks.push(crate::state::Track::new(
            "Track 1".to_string(),
            0.0,
            2,
            2,
            0,
            0,
        ));
        state.session.ensure_track_slots("Track 1");
        let slot = state
            .session
            .slot_mut("Track 1", 1)
            .expect("scene 1 slot exists");
        slot.clip = Some(crate::state::SlotClipRef {
            clip_id: "clip-1".to_string(),
            groove: None,
            launch_mode: crate::state::LaunchMode::default(),
            launch_quantization: crate::state::LaunchQuantization::default(),
            loop_enabled: true,
            loop_start_samples: 0,
            loop_end_samples: 0,
        });
        slot.play_stop_icon = Some(true);
        state.selected_scene = Some(1);
    }

    let _ = app.update(Message::TransportPlay);

    assert!(app.transport.live_session_playing);
    let state = app.state.read().expect("state lock poisoned");
    let runtime = state
        .slot_runtimes
        .get(&("Track 1".to_string(), 1))
        .expect("scene 1 slot queued");
    assert_eq!(runtime.state, crate::state::SlotPlayState::Queued);
    assert!(
        !state
            .slot_runtimes
            .contains_key(&("Track 1".to_string(), 0)),
        "scene 0 must not start when scene 1 is selected"
    );
}

#[test]
fn core_toggle_loop_and_punch_require_ranges() {
    let mut app = Maolan::default();

    let _ = app.update(Message::ToggleLoop);
    let _ = app.update(Message::TogglePunch);
    assert!(!app.transport.loop_enabled);
    assert!(!app.transport.punch_enabled);

    app.transport.loop_range_samples = Some((10, 20));
    app.transport.punch_range_samples = Some((30, 40));
    let _ = app.update(Message::ToggleLoop);
    let _ = app.update(Message::TogglePunch);

    assert!(app.transport.loop_enabled);
    assert!(app.transport.punch_enabled);
}

#[test]
fn stop_after_recording_disarms_record_toggle() {
    let mut app = Maolan::default();
    app.transport.record_armed = true;
    app.transport.playing = true;

    let _ = app.update(Message::TransportStop);

    assert!(!app.transport.playing);
    assert!(
        !app.transport.record_armed,
        "stopping the transport after a recording turns the arm toggle off"
    );
}

#[test]
fn stop_while_armed_but_idle_keeps_record_toggle() {
    let mut app = Maolan::default();
    app.transport.record_armed = true;
    app.transport.playing = false;

    let _ = app.update(Message::TransportStop);

    assert!(
        app.transport.record_armed,
        "stop without playback does not cancel an upcoming recording"
    );
}

#[test]
fn transport_set_loop_and_punch_range_normalize_invalid_ranges() {
    let mut app = Maolan::default();

    let _ = app.update(Message::SetLoopRange(Some((20, 10))));
    let _ = app.update(Message::SetPunchRange(Some((40, 10))));
    assert!(app.transport.loop_range_samples.is_none());
    assert!(app.transport.punch_range_samples.is_none());
    assert!(!app.transport.loop_enabled);
    assert!(!app.transport.punch_enabled);

    let _ = app.update(Message::SetLoopRange(Some((10, 20))));
    let _ = app.update(Message::SetPunchRange(Some((30, 40))));
    assert_eq!(app.transport.loop_range_samples, Some((10, 20)));
    assert_eq!(app.transport.punch_range_samples, Some((30, 40)));
    assert!(app.transport.loop_enabled);
    assert!(app.transport.punch_enabled);
}

#[test]
fn transport_playback_tick_updates_tempo_and_time_signature_inputs() {
    let mut app = Maolan {
        timing: TimingState {
            last_sent_tempo_bpm: None,
            last_sent_time_signature: None,
            ..Default::default()
        },
        prefs_midi_clock_master: None,
        ..Maolan::default()
    };

    let _ = app.update(Message::PlaybackTick);

    assert_eq!(app.timing.tempo_input, "120.00");
    assert_eq!(app.timing.time_signature_num_input, "4");
    assert_eq!(app.timing.time_signature_denom_input, "4");
    assert_eq!(app.timing.last_sent_tempo_bpm, Some(120.0));
    assert_eq!(app.timing.last_sent_time_signature, Some((4, 4)));
}

#[test]
fn confirm_close_cancel_clears_modal_and_resets_exit_flag() {
    let mut app = Maolan {
        modal: Some(Show::UnsavedChanges),
        session_ops: SessionOpsState {
            pending_exit_after_save: true,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::ConfirmCloseCancel);

    assert!(app.modal.is_none());
    assert!(!app.session_ops.pending_exit_after_save);
    assert_eq!(
        app.state.read().expect("state lock poisoned").message,
        "Close cancelled"
    );
}

#[test]
fn escape_pressed_closes_add_track_modal_and_marker_dialog() {
    let mut app = Maolan {
        modal: Some(Show::AddTrack),
        ..Maolan::default()
    };
    app.track_marker.open(crate::state::MarkerDialog {
        sample: 10,
        marker_index: None,
        name: "Marker".to_string(),
    });

    let _ = app.update(Message::EscapePressed);
    assert!(app.modal.is_none());
    assert!(app.track_marker.is_open());

    let _ = app.update(Message::EscapePressed);
    assert!(!app.track_marker.is_open());
}

#[test]
fn escape_pressed_closes_audio_editor() {
    let mut app = Maolan::default();
    app.state.write().expect("state lock poisoned").view = crate::state::View::AudioEditor;

    let _ = app.update(Message::EscapePressed);

    assert!(matches!(
        app.state.read().expect("state lock poisoned").view,
        crate::state::View::Workspace
    ));
}

#[test]
fn add_track_submit_rejects_duplicate_name() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(crate::state::Track::new(
            "Existing".to_string(),
            0.0,
            1,
            1,
            0,
            0,
        ));
    app.modal = Some(Show::AddTrack);
    app.add_track
        .update(&Message::AddTrack(crate::message::AddTrack::Name(
            "Existing".to_string(),
        )));

    let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

    assert_eq!(
        app.state.read().expect("state lock poisoned").tracks.len(),
        1
    );
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .message
            .contains("Track 'Existing' already exists"),
        "expected error message, got: {}",
        app.state.read().expect("state lock poisoned").message
    );
    assert!(app.modal.is_some());
}

#[test]
fn add_folder_submit_rejects_duplicate_name() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(crate::state::Track::new(
            "Existing".to_string(),
            0.0,
            1,
            1,
            0,
            0,
        ));
    app.modal = Some(Show::AddFolder);
    app.add_track
        .update(&Message::AddTrack(crate::message::AddTrack::Name(
            "Existing".to_string(),
        )));
    app.add_track
        .update(&Message::AddTrack(crate::message::AddTrack::IsFolder(true)));

    let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

    assert_eq!(
        app.state.read().expect("state lock poisoned").tracks.len(),
        1
    );
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .all(|t| !t.is_folder),
        "existing track should not have been converted to folder"
    );
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .message
            .contains("Track 'Existing' already exists"),
        "expected error message, got: {}",
        app.state.read().expect("state lock poisoned").message
    );
    assert!(app.modal.is_some());
}

#[test]
fn live_view_add_track_submit_ensures_session_slots() {
    let mut app = Maolan::default();

    let _ = app.update(Message::Show(Show::AddTrack));
    assert!(matches!(app.modal, Some(Show::AddTrack)));
    app.add_track
        .update(&Message::AddTrack(crate::message::AddTrack::Name(
            "Live Track".to_string(),
        )));

    let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

    assert!(app.modal.is_none());
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .session
            .slots
            .contains_key("Live Track"),
        "expected session slots to be created for the new track"
    );
}

#[test]
fn live_view_add_track_rejects_duplicate_name() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(crate::state::Track::new(
            "Live Track".to_string(),
            0.0,
            1,
            1,
            0,
            0,
        ));

    let _ = app.update(Message::Show(Show::AddTrack));
    app.add_track
        .update(&Message::AddTrack(crate::message::AddTrack::Name(
            "Live Track".to_string(),
        )));

    let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

    assert_eq!(
        app.state.read().expect("state lock poisoned").tracks.len(),
        1
    );
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .message
            .contains("Track 'Live Track' already exists"),
        "expected error message, got: {}",
        app.state.read().expect("state lock poisoned").message
    );
    assert!(app.modal.is_some());
}

#[test]
fn set_snap_mode_updates_state() {
    let mut app = Maolan::default();

    let _ = app.update(Message::SetSnapMode(SnapMode::Sixteenth));

    assert_eq!(app.timing.snap_mode, SnapMode::Sixteenth);
}

#[test]
fn set_midi_snap_mode_updates_state() {
    let mut app = Maolan::default();

    let _ = app.update(Message::SetMidiSnapMode(SnapMode::Beat));

    assert_eq!(app.timing.midi_snap_mode, SnapMode::Beat);
}

#[test]
fn recording_preview_tick_tracks_current_sample_and_respects_punch() {
    let mut app = Maolan {
        transport: TransportUiState {
            playing: true,
            record_armed: true,
            transport_samples: 96.0,
            ..Default::default()
        },
        rec: RecordingPreviewState {
            recording_preview_start_sample: Some(0),
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::RecordingPreviewTick);
    assert_eq!(app.rec.recording_preview_sample, Some(96));

    app.transport.punch_enabled = true;
    app.transport.punch_range_samples = Some((100, 120));
    let _ = app.update(Message::RecordingPreviewTick);
    assert!(app.rec.recording_preview_sample.is_none());
}

#[test]
fn recording_preview_uses_capture_peaks_and_ignores_late_replies() {
    let mut app = Maolan {
        transport: TransportUiState {
            playing: true,
            record_armed: true,
            transport_samples: 64.0,
            ..Default::default()
        },
        rec: RecordingPreviewState {
            recording_preview_start_sample: Some(0),
            ..Default::default()
        },
        ..Maolan::default()
    };
    let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 2, 0, 0);
    track.armed = true;
    track.meter_out_db = vec![-6.0, -90.0];
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);

    let _ = app.update(Message::RecordingPreviewPeaksTick);
    assert!(app.rec.recording_preview_peaks.is_empty());
    let reply = maolan_engine::message::QueryReply::RecordingPeaks(vec![
        maolan_engine::message::RecordingPeakPreview {
            track_name: "Track".into(),
            start_sample: 12,
            length_samples: 48_000,
            peaks: std::sync::Arc::new(vec![vec![[-0.8, 0.2]], vec![[-0.4, 0.9]]]),
        },
    ]);
    let _ = app.update(Message::EngineQueryReply(reply.clone()));
    let preview = app
        .rec
        .recording_preview_peaks
        .get("Track")
        .expect("preview peaks");
    assert_eq!(preview.start_sample, 12);
    assert_eq!(preview.length_samples, 48_000);
    assert_eq!(preview.peaks[0], vec![[-0.8, 0.2]]);
    // The second output meter was silent; captured audio still draws.
    assert_eq!(preview.peaks[1], vec![[-0.4, 0.9]]);
    app.rec.stop_recording_preview();
    let _ = app.update(Message::EngineQueryReply(reply));
    assert!(app.rec.recording_preview_peaks.is_empty());
}

#[test]
fn transport_record_toggle_arms_when_session_exists_and_disarms_when_already_armed() {
    let mut app = Maolan {
        session_dir: Some(PathBuf::from("/tmp/session")),
        transport: TransportUiState {
            playing: true,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::TransportRecordToggle);
    assert!(app.transport.record_armed);
    assert_eq!(app.rec.recording_preview_start_sample, Some(0));

    let _ = app.update(Message::TransportRecordToggle);
    assert!(!app.transport.record_armed);
    assert!(!app.transport.pending_record_after_save);
    assert!(app.rec.recording_preview_start_sample.is_none());
}

#[test]
fn transport_record_toggle_without_session_sets_pending_record() {
    let mut app = Maolan::default();

    let _ = app.update(Message::TransportRecordToggle);

    assert!(app.transport.pending_record_after_save);
    assert!(!app.transport.record_armed);
}

#[cfg(unix)]
#[test]
fn session_message_switches_view_to_session() {
    let mut app = Maolan::default();
    let _ = app.update(Message::Session);
    assert_eq!(
        app.state.read().expect("state lock poisoned").view,
        crate::state::View::Session
    );
}

#[test]
fn workspace_message_switches_view_back_from_session() {
    let mut app = Maolan::default();
    let _ = app.update(Message::Session);
    let _ = app.update(Message::Workspace);
    assert_eq!(
        app.state.read().expect("state lock poisoned").view,
        crate::state::View::Workspace
    );
}
