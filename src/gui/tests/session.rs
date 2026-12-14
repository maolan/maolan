use super::*;

#[test]
fn normalize_recent_session_paths_trims_deduplicates_and_limits() {
    let paths = vec![
        "  /a  ".to_string(),
        "".to_string(),
        "/b".to_string(),
        "/a".to_string(),
        "   ".to_string(),
    ];

    let normalized = Maolan::normalize_recent_session_paths(paths);
    assert_eq!(normalized, vec!["/a".to_string(), "/b".to_string()]);
    assert!(normalized.len() <= crate::consts::gui_mod::MAX_RECENT_SESSIONS);
}

#[test]
fn session_save_and_load_roundtrip_preserves_arrangement_zoom() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_zoom_session_{unique}"));

    let app = Maolan {
        ui: UiState {
            zoom_visible_bars: 6.5,
            ..Default::default()
        },
        ..Maolan::default()
    };
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let mut restored = Maolan {
        ui: UiState {
            zoom_visible_bars: 42.0,
            ..Default::default()
        },
        ..Maolan::default()
    };
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");

    assert!((restored.ui.zoom_visible_bars - 6.5).abs() < f32::EPSILON);

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_preserves_master_output_level() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_master_session_{unique}"));

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.hw_out_level = -7.5;
        state.hw_out_balance = 0.25;
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    assert_eq!(session["transport"]["hw_out_level"].as_f64(), Some(-7.5));
    assert_eq!(session["transport"]["hw_out_balance"].as_f64(), Some(0.25));

    let mut restored = Maolan::default();
    {
        let mut state = restored.state.write().expect("state lock poisoned");
        state.hw_out_level = 0.0;
        state.hw_out_balance = 0.0;
    }
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");

    {
        let state = restored.state.read().expect("state lock poisoned");
        assert!((state.hw_out_level - -7.5).abs() < f32::EPSILON);
        assert!((state.hw_out_balance - 0.25).abs() < f32::EPSILON);
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_preserves_track_positions() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_track_pos_session_{unique}"));

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.tracks.push(crate::state::Track::new(
            "Drums".to_string(),
            0.0,
            2,
            2,
            0,
            0,
        ));
        if let Some(track) = state.tracks.iter_mut().find(|t| t.name == "Drums") {
            track.position = maolan_widgets::iced::Point::new(123.0, 456.0);
        }
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    let track = session["tracks"]
        .as_array()
        .expect("tracks array")
        .iter()
        .find(|t| t["name"].as_str() == Some("Drums"))
        .expect("Drums track");
    assert!((track["position"]["x"].as_f64().unwrap_or(0.0) - 123.0).abs() < f64::EPSILON);
    assert!((track["position"]["y"].as_f64().unwrap_or(0.0) - 456.0).abs() < f64::EPSILON);

    let mut restored = Maolan::default();
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        let pending = state
            .pending_track_positions
            .get("Drums")
            .copied()
            .expect("pending position for Drums");
        assert!((pending.x - 123.0).abs() < f32::EPSILON);
        assert!((pending.y - 456.0).abs() < f32::EPSILON);
    }

    let _ = restored.update(Message::Response(Ok(
        maolan_engine::message::Action::AddTrack {
            name: "Drums".to_string(),
            audio_ins: 2,
            audio_outs: 2,
            midi_ins: 0,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        },
    )));
    {
        let state = restored.state.read().expect("state lock poisoned");
        let track = state
            .tracks
            .iter()
            .find(|t| t.name == "Drums")
            .expect("Drums track after response");
        assert!((track.position.x - 123.0).abs() < f32::EPSILON);
        assert!((track.position.y - 456.0).abs() < f32::EPSILON);
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_preserves_musical_key() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_musical_key_session_{unique}"));

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.musical_key = crate::state::MusicalKey {
            root: crate::state::NoteName::FSharp,
            mode: crate::state::KeyMode::Minor,
        };
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    assert_eq!(
        session["transport"]["musical_key"].as_str(),
        Some("F# minor")
    );

    let mut restored = Maolan::default();
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        assert_eq!(
            state.musical_key,
            crate::state::MusicalKey {
                root: crate::state::NoteName::FSharp,
                mode: crate::state::KeyMode::Minor
            }
        );
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_preserves_song_scale_metadata() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_song_scale_session_{unique}"));

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.piano_scale_root = crate::message::PianoScaleRoot::FSharp;
        state.piano_scale = crate::message::PianoScale::HungarianMinor;
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    assert_eq!(session["metadata"]["scale_root"].as_str(), Some("F#"));
    assert_eq!(
        session["metadata"]["scale_mode"].as_str(),
        Some("Hungarian Minor")
    );

    let mut restored = Maolan::default();
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        assert_eq!(
            state.piano_scale_root,
            crate::message::PianoScaleRoot::FSharp
        );
        assert_eq!(
            state.piano_scale,
            crate::message::PianoScale::HungarianMinor
        );
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_load_without_musical_key_defaults_to_c_major() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_legacy_key_session_{unique}"));

    let app = Maolan::default();
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let mut session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    session["transport"]
        .as_object_mut()
        .expect("transport object")
        .remove("musical_key");
    let mut file = File::create(&session_path).expect("rewrite saved session");
    serde_json::to_writer_pretty(&mut file, &session).expect("write legacy session");

    let mut restored = Maolan::default();
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load legacy session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        assert_eq!(state.musical_key, crate::state::MusicalKey::default());
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[cfg(unix)]
#[test]
fn session_save_with_jack_writes_current_jack_routing() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_jack_save_{unique}"));
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.selected_backend = crate::state::AudioBackendOption::Jack;
        state.jack_graph = test_jack_graph();
    }

    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session: serde_json::Value = serde_json::from_reader(
        File::open(session_root.join("main.json")).expect("open saved session"),
    )
    .expect("parse saved session");
    assert_eq!(
        session["jack_routing"]["connections"][0]["source"].as_str(),
        Some("system:capture_1")
    );
    assert_eq!(
        session["jack_routing"]["connections"][0]["destination"].as_str(),
        Some("maolan:in_1")
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[cfg(unix)]
#[test]
fn session_save_with_non_jack_preserves_loaded_jack_routing() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_jack_preserve_{unique}"));
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        select_non_jack_backend(&mut state);
        state.jack_session_routing = Some(test_jack_graph());
        state.jack_graph = maolan_engine::message::JackGraphInfo::default();
    }

    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session: serde_json::Value = serde_json::from_reader(
        File::open(session_root.join("main.json")).expect("open saved session"),
    )
    .expect("parse saved session");
    assert_eq!(
        session["jack_routing"]["connections"][0]["source"].as_str(),
        Some("system:capture_1")
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[cfg(unix)]
#[test]
fn session_load_with_non_jack_keeps_but_ignores_jack_routing() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_jack_ignore_{unique}"));
    let app = Maolan::default();
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");
    let session_path = session_root.join("main.json");
    let mut session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open session"))
            .expect("parse session");
    session["jack_routing"] = serde_json::to_value(test_jack_graph()).unwrap();
    serde_json::to_writer_pretty(
        File::create(&session_path).expect("rewrite session"),
        &session,
    )
    .expect("write session");

    let mut restored = Maolan::default();
    {
        let mut state = restored.state.write().expect("state lock poisoned");
        select_non_jack_backend(&mut state);
    }
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    let state = restored.state.read().expect("state lock poisoned");
    assert_eq!(
        state
            .jack_session_routing
            .as_ref()
            .and_then(|routing| routing.connections.first())
            .map(|connection| connection.source.as_str()),
        Some("system:capture_1")
    );
    assert!(state.jack_graph.connections.is_empty());

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_restores_open_automation_lanes_without_growing_height() {
    use crate::message::{TrackAutomationMode, TrackAutomationTarget};
    use crate::state::{Track, TrackAutomationLane};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root =
        std::env::temp_dir().join(format!("maolan_track_automation_session_{unique}"));

    let saved_height = 200.0_f32;
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state
            .tracks
            .push(Track::new("Drums".to_string(), 0.0, 2, 2, 0, 0));
        if let Some(track) = state.tracks.iter_mut().find(|t| t.name == "Drums") {
            track.height = saved_height;
            track.automation_mode = TrackAutomationMode::Touch;
            track.automation_lanes.push(TrackAutomationLane {
                target: TrackAutomationTarget::Volume,
                visible: true,
                points: vec![],
            });
        }
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let mut restored = Maolan::default();
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        let (lanes, mode) = state
            .pending_track_automation
            .get("Drums")
            .expect("pending automation for Drums");
        assert_eq!(lanes.len(), 1);
        assert!(lanes[0].visible);
        assert_eq!(*mode, TrackAutomationMode::Touch);
    }

    let _ = restored.update(Message::Response(Ok(
        maolan_engine::message::Action::AddTrack {
            name: "Drums".to_string(),
            audio_ins: 2,
            audio_outs: 2,
            midi_ins: 0,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        },
    )));
    {
        let state = restored.state.read().expect("state lock poisoned");
        let track = state
            .tracks
            .iter()
            .find(|t| t.name == "Drums")
            .expect("Drums track after response");
        assert_eq!(track.automation_lane_count(), 1);
        assert!(track.automation_lanes[0].visible);
        assert_eq!(track.automation_mode, TrackAutomationMode::Touch);
        // Height must equal the saved combined height, not grow by a lane step.
        assert!((track.height - saved_height).abs() < f32::EPSILON);
        assert!(!state.pending_track_automation.contains_key("Drums"));
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_and_load_roundtrip_preserves_plugin_positions() {
    use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_plugin_pos_session_{unique}"));

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state
            .clap_plugins
            .push(maolan_engine::clap::ClapPluginInfo {
                id: "test.plugin".to_string(),
                name: "Test Plugin".to_string(),
                path: "/fake/path/test.clap::test.plugin".to_string(),
                capabilities: None,
            });
    }
    let track_name = "Synth".to_string();
    let plugin = PluginGraphPlugin {
        node: PluginGraphNode::ClapPluginInstance(0),
        instance_id: 0,
        format: "CLAP".to_string(),
        uri: "test.clap".to_string(),
        plugin_id: "test.plugin".to_string(),
        name: "Test Plugin".to_string(),
        main_audio_inputs: 2,
        main_audio_outputs: 2,
        audio_inputs: 2,
        audio_outputs: 2,
        midi_inputs: 0,
        midi_outputs: 0,
        state: None,
        bypassed: false,
    };
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state
            .plugin_graphs_by_track
            .insert(track_name.clone(), (vec![plugin.clone()], vec![]));
        state
            .plugin_graph_plugin_positions
            .entry(track_name.clone())
            .or_default()
            .insert(
                plugin.instance_id,
                maolan_widgets::iced::Point::new(242.0, 410.0),
            );
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    let pos = session["graphs"][&track_name]["plugin_positions"]["0"]
        .as_object()
        .expect("plugin position");
    assert!((pos["x"].as_f64().unwrap_or(0.0) - 242.0).abs() < f64::EPSILON);
    assert!((pos["y"].as_f64().unwrap_or(0.0) - 410.0).abs() < f64::EPSILON);

    let mut restored = Maolan::default();
    {
        let mut state = restored.state.write().expect("state lock poisoned");
        state
            .clap_plugins
            .push(maolan_engine::clap::ClapPluginInfo {
                id: "test.plugin".to_string(),
                name: "Test Plugin".to_string(),
                path: "/fake/path/test.clap::test.plugin".to_string(),
                capabilities: None,
            });
    }
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");
    {
        let state = restored.state.read().expect("state lock poisoned");
        let positions = state
            .plugin_graph_plugin_positions
            .get(&track_name)
            .expect("track plugin positions");
        let loaded = positions
            .get(&plugin.instance_id)
            .copied()
            .expect("plugin position");
        assert!((loaded.x - 242.0).abs() < f32::EPSILON);
        assert!((loaded.y - 410.0).abs() < f32::EPSILON);
    }

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_load_without_saved_arrangement_zoom_keeps_current_zoom() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_zoom_session_compat_{unique}"));

    let app = Maolan {
        ui: UiState {
            zoom_visible_bars: 5.0,
            ..Default::default()
        },
        ..Maolan::default()
    };
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let mut session: Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    session["ui"]
        .as_object_mut()
        .expect("ui object")
        .remove("zoom_visible_bars");
    serde_json::to_writer_pretty(
        File::create(&session_path).expect("rewrite session"),
        &session,
    )
    .expect("write compatibility session");

    let mut restored = Maolan {
        ui: UiState {
            zoom_visible_bars: 42.0,
            ..Default::default()
        },
        ..Maolan::default()
    };
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");

    assert!((restored.ui.zoom_visible_bars - 42.0).abs() < f32::EPSILON);

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_save_includes_per_track_midi_editor_view_mode() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_midi_view_mode_save_{unique}"));

    let app = Maolan {
        ..Maolan::default()
    };
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut track = crate::state::Track::new("Drums".to_string(), 0.0, 2, 2, 1, 1);
        track.midi.editor_view_mode = crate::message::MidiEditorViewMode::DrumGrid;
        state.tracks.push(track);
    }
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    let tracks = session["tracks"].as_array().expect("tracks array");
    let drum_track = tracks
        .iter()
        .find(|t| t["name"] == "Drums")
        .expect("drums track");
    assert_eq!(
        drum_track["midi"]["editor_view_mode"],
        serde_json::json!("drumgrid")
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn session_load_populates_pending_track_midi_editor_view_mode() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_midi_view_mode_load_{unique}"));

    let session = serde_json::json!({
        "tracks": [{
            "name": "Drums",
            "level": 0.0,
            "balance": 0.0,
            "armed": false,
            "muted": false,
            "phase_inverted": false,
            "soloed": false,
            "input_monitor": false,
            "disk_monitor": true,
            "frozen": false,
            "height": 100.0,
            "audio": { "clips": [], "ins": 2, "outs": 2 },
            "midi": { "clips": [], "ins": 1, "outs": 1, "editor_view_mode": "drumgrid" },
            "position": { "x": 0.0, "y": 0.0 },
            "automation_mode": "read"
        }],
        "connections": [],
        "transport": {
            "loop_range_samples": null,
            "loop_enabled": false,
            "punch_range_samples": null,
            "punch_enabled": false,
            "sample_rate_hz": 48000,
            "tempo": 120.0,
            "time_signature_num": 4,
            "time_signature_denom": 4,
            "tempo_points": [{"sample": 0, "bpm": 120.0}],
            "time_signature_points": [{"sample": 0, "numerator": 4, "denominator": 4}]
        },
        "ui": {
            "tracks_width": 200.0,
            "mixer_height": 300.0,
            "zoom_visible_bars": 8.0,
            "snap_mode": "bar",
            "midi_snap_mode": "bar"
        },
        "export": {
            "sample_rate_hz": 48000,
            "format_wav": true,
            "format_flac": false,
            "format_mp3": false,
            "format_ogg": false,
            "bit_depth": "int24",
            "render_mode": "mixdown",
            "hw_out_ports": [],
            "realtime_fallback": false,
            "normalize": false,
            "normalize_mode": "peak",
            "normalize_dbfs_input": "-1.0",
            "normalize_lufs_input": "-14.0",
            "normalize_dbtp_input": "-1.0",
            "normalize_tp_limiter": false,
            "master_limiter": false,
            "master_limiter_ceiling_input": "-1.0"
        },
        "midi_learn_global": {
            "play_pause": null,
            "stop": null,
            "record_toggle": null
        }
    });

    fs::create_dir_all(&session_root).expect("create session dir");
    let session_path = session_root.join("main.json");
    serde_json::to_writer_pretty(
        File::create(&session_path).expect("create session file"),
        &session,
    )
    .expect("write session");

    let mut restored = Maolan {
        ..Maolan::default()
    };
    let _ = restored
        .load(session_root.to_string_lossy().to_string())
        .expect("load session");

    assert!(
        matches!(
            restored
                .pending
                .pending_track_midi_editor_view_mode
                .get("Drums"),
            Some(crate::message::MidiEditorViewMode::DrumGrid)
        ),
        "expected DrumGrid in pending map, got {:?}",
        restored
            .pending
            .pending_track_midi_editor_view_mode
            .get("Drums")
    );

    let _ = restored.update(Message::Response(Ok(Action::AddTrack {
        name: "Drums".to_string(),
        audio_ins: 2,
        audio_outs: 2,
        midi_ins: 1,
        midi_outs: 1,
        folder: false,
        mixosc_addr: None,
    })));
    assert_eq!(
        restored.state.read().unwrap().tracks[0]
            .midi
            .editor_view_mode,
        crate::message::MidiEditorViewMode::DrumGrid
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn undo_track_removal_restores_midi_editor_view_mode() {
    let mut app = Maolan::default();
    let mut track = crate::state::Track::new("Drums".into(), 0.0, 0, 2, 1, 0);
    track.midi.editor_view_mode = crate::message::MidiEditorViewMode::DrumGrid;
    app.state.write().unwrap().tracks.push(track);

    let _ = app.update(Message::Response(Ok(Action::RemoveTrack("Drums".into()))));
    let _ = app.update(Message::Response(Ok(Action::AddTrack {
        name: "Drums".into(),
        audio_ins: 0,
        audio_outs: 2,
        midi_ins: 1,
        midi_outs: 0,
        folder: false,
        mixosc_addr: None,
    })));

    let state = app.state.read().unwrap();
    let track = state
        .tracks
        .iter()
        .find(|track| track.name == "Drums")
        .unwrap();
    assert_eq!(
        track.midi.editor_view_mode,
        crate::message::MidiEditorViewMode::DrumGrid
    );
}
