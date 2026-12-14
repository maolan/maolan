use super::*;

#[test]
fn zoom_slider_roundtrip_preserves_visible_bars() {
    for visible_bars in [0.25, 1.0, 2.0, 4.0, 16.0, 64.0, 256.0] {
        let slider = visible_bars_to_zoom_slider(visible_bars);
        let roundtrip = zoom_slider_to_visible_bars(slider);
        assert!((roundtrip - visible_bars).abs() < 0.001);
    }
}

#[test]
fn zoom_slider_midpoint_is_geometric_midpoint() {
    let midpoint = zoom_slider_to_visible_bars(0.5);
    assert!((midpoint - 8.0).abs() < 0.001);
}

#[test]
fn export_range_selection_updates_selected_range() {
    let mut app = Maolan::default();
    for range in [
        ExportRange::Loop,
        ExportRange::Punch,
        ExportRange::All,
        ExportRange::Session,
    ] {
        let _ = app.update(Message::ExportRangeSelected(range));
        assert_eq!(app.transfer.export_range, range);
    }
}

#[test]
fn simple_ui_render_mode_disables_normalize() {
    let mut app = Maolan {
        transfer: TransferState {
            export_format_flac: true,
            export_normalize: true,
            ..Default::default()
        },
        ..Maolan::default()
    };
    let surround = crate::state::Track::new("Surround".to_string(), 0.0, 1, 4, 0, 0);
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.selected.insert("Surround".to_string());
        state.tracks.push(surround);
    }

    let _ = app.update(Message::ExportRenderModeSelected(
        ExportRenderMode::StemsPostFader,
    ));
    assert!(!app.transfer.export_normalize);
    assert!(app.transfer.export_format_flac);
}

#[test]
fn simple_ui_hw_settings_clamp_numeric_values() {
    let mut app = Maolan::default();

    let _ = app.update(Message::HWSampleRateChanged(0));
    let _ = app.update(Message::HWPeriodFramesChanged(3));
    let _ = app.update(Message::HWNPeriodsChanged(0));
    let _ = app.update(Message::HWSyncModeToggled(true));

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(state.hw_sample_rate_hz, 1);
    assert_eq!(state.oss_period_frames, 4);
    assert_eq!(state.oss_nperiods, 1);
    assert!(state.oss_sync_mode);
}

#[test]
fn track_selection_modifier_messages_require_loaded_hw() {
    let mut app = Maolan::default();
    app.state.write().expect("state lock poisoned").hw_loaded = false;

    let _ = app.update(Message::ShiftPressed);
    assert!(!app.state.read().expect("state lock poisoned").shift);

    app.state.write().expect("state lock poisoned").hw_loaded = true;
    let _ = app.update(Message::ShiftPressed);
    assert!(app.state.read().expect("state lock poisoned").shift);
    let _ = app.update(Message::CtrlPressed);
    assert!(app.state.read().expect("state lock poisoned").ctrl);
}

#[test]
fn remove_selected_plugin_graph_connection_works_without_loaded_hw() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.hw_loaded = false;
        state.view = crate::state::View::TrackPlugins;
        state.plugin_graph_track = Some("Track".to_string());
        state.plugin_graph_selected_connections.insert(0);
        state
            .plugin_graph_connections
            .push(maolan_engine::message::PluginGraphConnection {
                from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                from_port: 0,
                to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
                to_port: 0,
                kind: Kind::Audio,
            });
    }

    let _ = app.update(Message::Remove);

    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .plugin_graph_selected_connections
            .is_empty()
    );
}

#[test]
fn remove_prefers_selected_connection_over_selected_viewed_track() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.view = crate::state::View::Workspace;
        state.hw_loaded = true;
        state.selected.insert("Synth".to_string());
        state.plugin_graph_track = Some("Synth".to_string());
        state.connection_view_selection =
            crate::state::ConnectionViewSelection::Connections(HashSet::from([0]));
        state.connections.push(crate::state::Connection {
            from_track: "Synth".to_string(),
            from_port: 0,
            to_track: "master".to_string(),
            to_port: 0,
            kind: Kind::Audio,
        });
    }

    let _ = app.update(Message::Remove);

    let state = app.state.read().expect("state lock poisoned");
    assert!(matches!(
        state.connection_view_selection,
        crate::state::ConnectionViewSelection::None
    ));
    assert_ne!(
        state.message,
        "Cannot delete 'Synth' while its connections are being viewed"
    );
}

#[test]
fn track_connect_response_updates_internal_graph_cache_not_track_connections() {
    let mut app = Maolan::default();

    let _ = app.update(Message::Response(Ok(Action::TrackConnectAudio {
        track_name: "Synth".to_string(),
        from: ConnectableRef::TrackInput,
        from_port: 0,
        to: ConnectableRef::TrackOutput,
        to_port: 0,
    })));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.connections.is_empty());
    let cached = state.connectable_connections_by_track.get("Synth").unwrap();
    assert_eq!(cached.len(), 1);
    assert_eq!(cached[0].from, ConnectableRef::TrackInput);
    assert_eq!(cached[0].to, ConnectableRef::TrackOutput);
    assert_eq!(
        state.message,
        "Connected Synth track input:0 -> track output:0"
    );
}

#[test]
fn track_disconnect_response_reports_internal_graph_not_hardware_route() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.plugin_graph_track = Some("Synth".to_string());
        state.connectable_connections.push(ConnectableConnection {
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
            kind: Kind::Audio,
        });
        let connectable_connections = state.connectable_connections.clone();
        state
            .connectable_connections_by_track
            .insert("Synth".to_string(), connectable_connections);
    }

    let _ = app.update(Message::Response(Ok(Action::TrackDisconnectAudio {
        track_name: "Synth".to_string(),
        from: ConnectableRef::TrackInput,
        from_port: 0,
        to: ConnectableRef::TrackOutput,
        to_port: 0,
    })));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.connections.is_empty());
    assert!(state.connectable_connections.is_empty());
    assert_eq!(
        state.message,
        "Disconnected Synth track input:0 -> track output:0"
    );
    assert!(!state.message.contains("hw:in"));
    assert!(!state.message.contains("hw:out"));
}

#[test]
fn track_selection_select_track_ctrl_adds_to_existing_selection() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.ctrl = true;
        state.selected.insert("A".to_string());
        state.connection_view_selection =
            crate::state::ConnectionViewSelection::Tracks(HashSet::from(["A".to_string()]));
    }

    let _ = app.update(Message::SelectTrack("B".to_string()));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.selected.contains("A"));
    assert!(state.selected.contains("B"));
    match &state.connection_view_selection {
        crate::state::ConnectionViewSelection::Tracks(set) => {
            assert!(set.contains("A"));
            assert!(set.contains("B"));
        }
        other => panic!("unexpected selection: {other:?}"),
    }
}

#[test]
fn track_selection_double_click_schedules_open_plugins() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .connections_last_track_click = Some(("Track".to_string(), Instant::now()));

    let _ = app.update(Message::SelectTrack("Track".to_string()));
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .connections_last_track_click
            .is_none()
    );
}

#[test]
fn track_setup_toggle_ignores_folder_tracks() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(crate::state::Track::new(
            "Folder".to_string(),
            0.0,
            0,
            0,
            0,
            0,
        ));
    app.state.write().expect("state lock poisoned").tracks[0].is_folder = true;

    let _ = app.update(Message::TrackSetupToggle("Folder".to_string()));

    assert!(!app.state.read().expect("state lock poisoned").tracks[0].setup_open);
}

#[test]
fn track_setup_toggle_expands_narrow_tracks_panel() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.tracks_width = Length::Fixed(200.0);
        state.tracks.push(crate::state::Track::new(
            "Track".to_string(),
            0.0,
            0,
            0,
            0,
            0,
        ));
    }

    let _ = app.update(Message::TrackSetupToggle("Track".to_string()));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.tracks[0].setup_open);
    assert_eq!(state.tracks_width, Length::Fixed(338.6557));
}

#[test]
fn track_setup_toggle_leaves_wide_tracks_panel_alone() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.tracks_width = Length::Fixed(420.0);
        state.tracks.push(crate::state::Track::new(
            "Track".to_string(),
            0.0,
            0,
            0,
            0,
            0,
        ));
    }

    let _ = app.update(Message::TrackSetupToggle("Track".to_string()));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.tracks[0].setup_open);
    assert_eq!(state.tracks_width, Length::Fixed(420.0));
}

#[test]
fn track_toggle_phase_ignores_folder_tracks() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(crate::state::Track::new(
            "Folder".to_string(),
            0.0,
            0,
            0,
            0,
            0,
        ));
    app.state.write().expect("state lock poisoned").tracks[0].is_folder = true;

    let _ = app.update(Message::Response(Ok(Action::TrackTogglePhase(
        "Folder".to_string(),
    ))));

    assert!(!app.state.read().expect("state lock poisoned").tracks[0].phase_inverted);
}

#[test]
fn session_io_save_folder_selected_none_cancels_pending_exit() {
    let mut app = Maolan {
        session_ops: SessionOpsState {
            pending_exit_after_save: true,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::SaveFolderSelected(None));

    assert!(!app.session_ops.pending_exit_after_save);
    assert_eq!(
        app.state.read().expect("state lock poisoned").message,
        "Close cancelled"
    );
}

#[test]
fn session_io_record_folder_selected_none_clears_pending_record() {
    let mut app = Maolan {
        transport: TransportUiState {
            pending_record_after_save: true,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::RecordFolderSelected(None));
    assert!(!app.transport.pending_record_after_save);
}

#[test]
fn session_io_open_folder_selected_without_autosave_sets_loading_state() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("maolan_open_session_{unique}"));
    fs::create_dir_all(&path).expect("create session dir");
    let mut app = Maolan {
        rec: RecordingPreviewState {
            recording_preview_start_sample: Some(1),
            recording_preview_sample: Some(2),
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::OpenFolderSelected(Some(path.clone())));
    assert_eq!(app.session_dir.as_ref(), Some(&path));
    assert_eq!(
        app.state.read().expect("state lock poisoned").message,
        "Loading session..."
    );
    assert!(app.rec.recording_preview_start_sample.is_none());

    fs::remove_dir_all(path).expect("cleanup session dir");
}

#[cfg(unix)]
#[test]
fn resolve_maolan_burn_binary_path_prefers_sibling_binary() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("generate-path-test-{unique}"));
    let bin_dir = root.join("target").join("debug");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let current_exe = bin_dir.join("maolan");
    fs::write(bin_dir.join("maolan-generate"), []).expect("touch sibling");

    let resolved = Maolan::resolve_maolan_burn_binary_path(Some(&current_exe), &root);

    assert_eq!(resolved, Some(bin_dir.join("maolan-generate")));
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn resolve_maolan_vocal_binary_path_prefers_sibling_binary() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("vocal-path-test-{unique}"));
    let bin_dir = root.join("target").join("debug");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let current_exe = bin_dir.join("maolan");
    fs::write(bin_dir.join("maolan-vocal"), []).expect("touch sibling");

    let resolved = Maolan::resolve_maolan_vocal_binary_path(Some(&current_exe));

    assert_eq!(resolved, Some(bin_dir.join("maolan-vocal")));
    let _ = fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn resolve_maolan_burn_binary_path_does_not_probe_parent_directory() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_nanos();
    let root = std::env::temp_dir().join(format!("generate-parent-test-{unique}"));
    let bin_dir = root.join("target").join("debug");
    fs::create_dir_all(&bin_dir).expect("bin dir");
    let current_exe = bin_dir.join("maolan");
    let parent_candidate = root.join("target").join("maolan-generate");
    fs::write(&parent_candidate, []).expect("touch parent candidate");

    let resolved = Maolan::resolve_maolan_burn_binary_path(Some(&current_exe), &root);

    assert_eq!(resolved, None);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn gui_generate_audio_defaults_match_generate_defaults() {
    let app = Maolan::default();
    assert_eq!(
        app.generate.generate_audio_cfg_scale_input,
        maolan_generate::DEFAULT_CFG_SCALE.to_string()
    );
}

#[test]
fn generate_audio_tags_with_timing_appends_bpm_and_time_signature() {
    assert_eq!(
        Maolan::generate_audio_tags_with_timing("rock, upbeat", 127.6, 7, 8),
        "rock,upbeat,128bpm,7/8 tempo signature"
    );
    assert_eq!(
        Maolan::generate_audio_tags_with_timing("", 120.0, 4, 4),
        "120bpm,4/4 tempo signature"
    );
}

#[test]
fn generate_audio_cfg_scale_input_preserves_decimal_text() {
    let mut app = Maolan::default();
    let _ = app.update(Message::GenerateAudioCfgScaleInput("6.1".to_string()));
    assert_eq!(app.generate.generate_audio_cfg_scale_input, "6.1");
}

#[test]
fn export_format_extension_returns_correct_extensions() {
    assert_eq!(Maolan::export_format_extension(ExportFormat::Wav), "wav");
    assert_eq!(Maolan::export_format_extension(ExportFormat::Flac), "flac");
    assert_eq!(Maolan::export_format_extension(ExportFormat::Mp3), "mp3");
    assert_eq!(Maolan::export_format_extension(ExportFormat::Ogg), "ogg");
}

#[test]
fn sanitize_export_component_replaces_special_chars() {
    assert_eq!(Maolan::sanitize_export_component("test/file"), "test_file");
    assert_eq!(Maolan::sanitize_export_component("test:file"), "test_file");
    assert_eq!(Maolan::sanitize_export_component("test file"), "test_file");
}

#[test]
fn sanitize_peak_file_component_replaces_special_chars() {
    assert_eq!(
        Maolan::sanitize_peak_file_component("track/name"),
        "track_name"
    );
    assert_eq!(Maolan::sanitize_peak_file_component("clip.wav"), "clip_wav");
}

#[test]
fn build_peak_file_rel_creates_correct_path() {
    let rel = Maolan::build_peak_file_rel("TestTrack", 5, "audio.wav");
    assert!(rel.contains("TestTrack"));
    assert!(rel.contains("5"));
    assert!(rel.ends_with(".json"));
}

#[test]
fn audio_clip_key_is_deterministic() {
    let key1 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
    let key2 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
    assert_eq!(key1, key2);
}

#[test]
fn audio_clip_key_differs_with_params() {
    let key1 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
    let key2 = Maolan::audio_clip_key("track1", "clip.wav", 200, 500, 0);
    assert_ne!(key1, key2);
}

#[test]
fn export_base_path_removes_extension() {
    let path = PathBuf::from("/tmp/session/test.wav");
    let base = Maolan::export_base_path(path);
    assert_eq!(base, PathBuf::from("/tmp/session/test"));
}

#[test]
fn sanitize_generated_track_base_name_cleans_input() {
    let sanitized = Maolan::sanitize_generated_track_base_name("My Track with spaces");
    assert!(sanitized.contains("My"));
    assert!(!sanitized.contains(' '));
}

#[test]
fn samples_per_beat_calculation() {
    let app = Maolan::default();
    let spp = app.transport.samples_per_beat(&app.state);

    assert!(spp > 0.0);
}

#[test]
fn samples_per_bar_calculation() {
    let app = Maolan::default();
    let spb = app.transport.samples_per_bar(&app.state);

    assert!(spb > 0.0);
}

#[test]
fn zoom_slider_visible_bars_roundtrip() {
    for i in 0..=20 {
        let position = i as f32 / 20.0;
        let visible = zoom_slider_to_visible_bars(position);
        let back = visible_bars_to_zoom_slider(visible);
        assert!(
            (back - position).abs() < 0.001,
            "Roundtrip failed at position {}",
            position
        );
    }
}

#[test]
fn zoom_slider_min_max() {
    assert_eq!(zoom_slider_to_visible_bars(0.0), MIN_ZOOM_VISIBLE_BARS);
    assert_eq!(zoom_slider_to_visible_bars(1.0), MAX_ZOOM_VISIBLE_BARS);
}

#[test]
fn pixels_per_sample_calculation() {
    let app = Maolan::default();
    let pps = app.pixels_per_sample();
    assert!(pps > 0.0);
}

#[test]
fn editor_width_px_calculation() {
    let app = Maolan::default();
    let width = app.editor_width_px();
    assert!(width >= 0.0);
}

#[test]
fn tracks_width_px_calculation() {
    let app = Maolan::default();
    let width = app.tracks_width_px();
    assert!(width >= 0.0);
}

#[test]
fn snap_interval_samples_returns_positive_value() {
    let app = Maolan::default();
    let interval = app.timing.snap_interval_samples(
        app.transport.samples_per_beat(&app.state),
        app.transport.samples_per_bar(&app.state),
    );

    assert!(interval > 0);
}

#[test]
fn snap_sample_to_bar_returns_valid_sample() {
    let app = Maolan::default();
    let sample = app.timing.snap_sample_to_bar(
        1000.0,
        app.transport.samples_per_beat(&app.state),
        app.transport.samples_per_bar(&app.state),
    );
    assert!(sample < 10000);
}

#[test]
fn beat_pixels_calculation() {
    let app = Maolan::default();
    let bp = app.beat_pixels();
    assert!(bp > 0.0);
}

#[test]
fn scan_track_templates_ignores_directories_without_track_json() {
    let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_scan_track_templates_{unique}"));
    let track_templates = temp_home.join(".config/maolan/daw/track_templates");
    let valid = track_templates.join("Valid");
    let invalid = track_templates.join("InvalidSession");
    fs::create_dir_all(&valid).unwrap();
    fs::create_dir_all(&invalid).unwrap();
    File::create(valid.join("track.json")).unwrap();
    File::create(invalid.join("main.json")).unwrap();

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let templates = scan_track_templates();

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    assert_eq!(templates, vec!["Valid".to_string()]);
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn scan_track_and_folder_templates_splits_by_is_folder() {
    let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home =
        std::env::temp_dir().join(format!("maolan_scan_track_and_folder_templates_{unique}"));
    let track_templates = temp_home.join(".config/maolan/daw/track_templates");
    let folder = track_templates.join("Drums");
    let track = track_templates.join("Synth");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&track).unwrap();
    fs::write(
            folder.join("track.json"),
            r#"{"track":{"name":"Drums","is_folder":true,"audio":{"ins":2,"outs":2},"midi":{"ins":0,"outs":0}}}"#,
        )
        .unwrap();
    fs::write(
            track.join("track.json"),
            r#"{"track":{"name":"Synth","is_folder":false,"audio":{"ins":2,"outs":2},"midi":{"ins":0,"outs":0}}}"#,
        )
        .unwrap();

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let (tracks, folders) = scan_track_and_folder_templates();

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    assert_eq!(tracks, vec!["Synth".to_string()]);
    assert_eq!(folders, vec!["Drums".to_string()]);
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn is_track_template_folder_reads_is_folder_flag() {
    let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_is_track_template_folder_{unique}"));
    let track_templates = temp_home.join(".config/maolan/daw/track_templates");
    let folder = track_templates.join("Drums");
    let track = track_templates.join("Synth");
    fs::create_dir_all(&folder).unwrap();
    fs::create_dir_all(&track).unwrap();
    fs::write(
        folder.join("track.json"),
        r#"{"track":{"name":"Drums","is_folder":true}}"#,
    )
    .unwrap();
    fs::write(
        track.join("track.json"),
        r#"{"track":{"name":"Synth","is_folder":false}}"#,
    )
    .unwrap();

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    assert!(is_track_template_folder("Drums"));
    assert!(!is_track_template_folder("Synth"));

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn scan_templates_ignores_directories_without_main_json() {
    let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_scan_templates_{unique}"));
    let session_templates = temp_home.join(".config/maolan/daw/session_templates");
    let valid = session_templates.join("Valid");
    let invalid = session_templates.join("Invalid");
    fs::create_dir_all(&valid).unwrap();
    fs::create_dir_all(&invalid).unwrap();
    File::create(valid.join("main.json")).unwrap();
    File::create(invalid.join("session.json")).unwrap();

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let templates = scan_templates();

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    assert_eq!(templates, vec!["Valid".to_string()]);
    let _ = fs::remove_dir_all(&temp_home);
}
