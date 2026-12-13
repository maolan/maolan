use super::*;
use crate::gui::tests::AUDIO_PEAK_TEST_GUARD as ENV_GUARD;
use serde_json::json;
use std::{
    fs,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn peak_test_root(label: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("maolan_{label}_{unique}"))
}

fn app_with_peak_clip(session_root: &Path, peaks: crate::state::ClipPeaks) -> Maolan {
    fs::create_dir_all(session_root.join("audio")).expect("create audio directory");
    Maolan::write_wav_f32(
        &session_root.join("audio/clip.wav"),
        &[0.1; 2048],
        1,
        48_000,
    )
    .expect("write test WAV");

    let app = Maolan::default();
    let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
    track.audio.clips.push(crate::state::AudioClip {
        name: "audio/clip.wav".to_string(),
        length: 2048,
        source_length_samples: 2048,
        peaks,
        ..Default::default()
    });
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    app
}

fn save_peak_test_session(app: &Maolan, session_root: &Path) {
    app.save(session_root.to_string_lossy().to_string())
        .expect("save peak test session");
}

#[test]
fn export_render_mode_to_json_mixdown() {
    let result = Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::Mixdown);
    assert_eq!(result, json!("mixdown"));
}

#[test]
fn export_render_mode_to_json_stems_post_fader() {
    let result =
        Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::StemsPostFader);
    assert_eq!(result, json!("stems_post_fader"));
}

#[test]
fn export_render_mode_to_json_stems_pre_fader() {
    let result =
        Maolan::export_render_mode_to_json(crate::message::ExportRenderMode::StemsPreFader);
    assert_eq!(result, json!("stems_pre_fader"));
}

#[test]
fn export_render_mode_from_json_mixdown() {
    let result = Maolan::export_render_mode_from_json(Some(&json!("mixdown")));
    assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
}

#[test]
fn export_render_mode_from_json_stems_post_fader() {
    let result = Maolan::export_render_mode_from_json(Some(&json!("stems_post_fader")));
    assert!(matches!(
        result,
        crate::message::ExportRenderMode::StemsPostFader
    ));
}

#[test]
fn export_render_mode_from_json_stems_pre_fader() {
    let result = Maolan::export_render_mode_from_json(Some(&json!("stems_pre_fader")));
    assert!(matches!(
        result,
        crate::message::ExportRenderMode::StemsPreFader
    ));
}

#[test]
fn export_render_mode_from_json_defaults_to_mixdown() {
    let result = Maolan::export_render_mode_from_json(Some(&json!("unknown")));
    assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
    let result = Maolan::export_render_mode_from_json(None);
    assert!(matches!(result, crate::message::ExportRenderMode::Mixdown));
}

#[test]
fn export_bit_depth_to_json_int16() {
    let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int16);
    assert_eq!(result, json!("int16"));
}

#[test]
fn export_bit_depth_to_json_int24() {
    let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int24);
    assert_eq!(result, json!("int24"));
}

#[test]
fn export_bit_depth_to_json_int32() {
    let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Int32);
    assert_eq!(result, json!("int32"));
}

#[test]
fn export_bit_depth_to_json_float32() {
    let result = Maolan::export_bit_depth_to_json(crate::message::ExportBitDepth::Float32);
    assert_eq!(result, json!("float32"));
}

#[test]
fn export_bit_depth_from_json_int16() {
    let result = Maolan::export_bit_depth_from_json(Some(&json!("int16")));
    assert!(matches!(result, crate::message::ExportBitDepth::Int16));
}

#[test]
fn export_bit_depth_from_json_int32() {
    let result = Maolan::export_bit_depth_from_json(Some(&json!("int32")));
    assert!(matches!(result, crate::message::ExportBitDepth::Int32));
}

#[test]
fn export_bit_depth_from_json_float32() {
    let result = Maolan::export_bit_depth_from_json(Some(&json!("float32")));
    assert!(matches!(result, crate::message::ExportBitDepth::Float32));
}

#[test]
fn export_bit_depth_from_json_defaults_to_int24() {
    let result = Maolan::export_bit_depth_from_json(Some(&json!("unknown")));
    assert!(matches!(result, crate::message::ExportBitDepth::Int24));
    let result = Maolan::export_bit_depth_from_json(None);
    assert!(matches!(result, crate::message::ExportBitDepth::Int24));
}

#[test]
fn export_dither_to_json_none() {
    let result = Maolan::export_dither_to_json(crate::message::ExportDither::None);
    assert_eq!(result, json!("none"));
}

#[test]
fn export_dither_to_json_rectangular() {
    let result = Maolan::export_dither_to_json(crate::message::ExportDither::Rectangular);
    assert_eq!(result, json!("rectangular"));
}

#[test]
fn export_dither_to_json_triangular() {
    let result = Maolan::export_dither_to_json(crate::message::ExportDither::Triangular);
    assert_eq!(result, json!("triangular"));
}

#[test]
fn export_dither_from_json_parses_variants() {
    let result = Maolan::export_dither_from_json(Some(&json!("none")));
    assert!(matches!(result, crate::message::ExportDither::None));
    let result = Maolan::export_dither_from_json(Some(&json!("rectangular")));
    assert!(matches!(result, crate::message::ExportDither::Rectangular));
    let result = Maolan::export_dither_from_json(Some(&json!("triangular")));
    assert!(matches!(result, crate::message::ExportDither::Triangular));
}

#[test]
fn export_dither_from_json_defaults_to_triangular() {
    let result = Maolan::export_dither_from_json(Some(&json!("unknown")));
    assert!(matches!(result, crate::message::ExportDither::Triangular));
    let result = Maolan::export_dither_from_json(None);
    assert!(matches!(result, crate::message::ExportDither::Triangular));
}

#[test]
fn musical_key_from_json_parses_key() {
    let result = Maolan::musical_key_from_json(Some(&json!("A minor")));
    assert_eq!(
        result,
        crate::state::MusicalKey {
            root: crate::state::NoteName::A,
            mode: crate::state::KeyMode::Minor
        }
    );
}

#[test]
fn musical_key_from_json_defaults_to_c_major() {
    assert_eq!(
        Maolan::musical_key_from_json(None),
        crate::state::MusicalKey::default()
    );
    assert_eq!(
        Maolan::musical_key_from_json(Some(&json!("not a key"))),
        crate::state::MusicalKey::default()
    );
    assert_eq!(
        Maolan::musical_key_from_json(Some(&json!(42))),
        crate::state::MusicalKey::default()
    );
}

#[test]
fn export_normalize_mode_to_json_peak() {
    let result = Maolan::export_normalize_mode_to_json(crate::message::ExportNormalizeMode::Peak);
    assert_eq!(result, json!("peak"));
}

#[test]
fn export_normalize_mode_to_json_loudness() {
    let result =
        Maolan::export_normalize_mode_to_json(crate::message::ExportNormalizeMode::Loudness);
    assert_eq!(result, json!("loudness"));
}

#[test]
fn export_normalize_mode_from_json_peak() {
    let result = Maolan::export_normalize_mode_from_json(Some(&json!("peak")));
    assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
}

#[test]
fn export_normalize_mode_from_json_loudness() {
    let result = Maolan::export_normalize_mode_from_json(Some(&json!("loudness")));
    assert!(matches!(
        result,
        crate::message::ExportNormalizeMode::Loudness
    ));
}

#[test]
fn export_normalize_mode_from_json_defaults_to_peak() {
    let result = Maolan::export_normalize_mode_from_json(Some(&json!("unknown")));
    assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
    let result = Maolan::export_normalize_mode_from_json(None);
    assert!(matches!(result, crate::message::ExportNormalizeMode::Peak));
}

#[test]
fn kind_to_json_audio() {
    assert_eq!(Maolan::kind_to_json(Kind::Audio), json!("audio"));
}

#[test]
fn kind_to_json_midi() {
    assert_eq!(Maolan::kind_to_json(Kind::MIDI), json!("midi"));
}

#[test]
fn kind_from_json_audio() {
    let result = Maolan::kind_from_json(&json!("audio"));
    assert_eq!(result, Some(Kind::Audio));
}

#[test]
fn kind_from_json_midi() {
    let result = Maolan::kind_from_json(&json!("midi"));
    assert_eq!(result, Some(Kind::MIDI));
}

#[test]
fn kind_from_json_unknown() {
    let result = Maolan::kind_from_json(&json!("unknown"));
    assert_eq!(result, None);
}

#[test]
fn save_track_as_template_writes_plugin_graph() {
    let _guard = ENV_GUARD.lock().expect("lock env guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_track_template_save_{unique}"));
    let template_dir = temp_home.join(".config/maolan/daw/track_templates/Drums");

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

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
        let plugin = maolan_engine::message::PluginGraphPlugin {
            node: maolan_engine::message::PluginGraphNode::ClapPluginInstance(0),
            instance_id: 0,
            format: "CLAP".to_string(),
            uri: "/fake/DrumMachine.clap".to_string(),
            plugin_id: "com.example.drummachine".to_string(),
            name: "Fake Drum Machine".to_string(),
            main_audio_inputs: 2,
            main_audio_outputs: 2,
            audio_inputs: 2,
            audio_outputs: 2,
            midi_inputs: 0,
            midi_outputs: 0,
            state: None,
            bypassed: false,
        };
        state.plugin_graphs_by_track.insert(
            "Drums".to_string(),
            (
                vec![plugin],
                vec![maolan_engine::message::PluginGraphConnection {
                    from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: maolan_engine::message::PluginGraphNode::ClapPluginInstance(0),
                    to_port: 0,
                    kind: Kind::Audio,
                }],
            ),
        );
    }

    let _ = app.save_track_as_template("Drums", template_dir.to_string_lossy().to_string());

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    let track_json_path = template_dir.join("track.json");
    assert!(track_json_path.exists(), "track template file should exist");
    let metadata = track_json_path.metadata().expect("file metadata");
    assert!(
        metadata.len() > 0,
        "track template file should not be empty"
    );
    let saved: serde_json::Value =
        serde_json::from_reader(File::open(&track_json_path).expect("open track template"))
            .expect("parse track template");

    let plugins = saved["graph"]["plugins"].as_array().expect("plugins array");
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0]["format"], "CLAP");
    // CLAP plugins should be saved by their plugin ID, not the full file path.
    assert_eq!(plugins[0]["uri"], "com.example.drummachine");

    let connections = saved["graph"]["connections"]
        .as_array()
        .expect("connections array");
    assert_eq!(connections.len(), 1);

    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn build_track_template_actions_replaces_default_bypass_with_saved_connections() {
    let app = Maolan::default();
    let json = json!({
        "track": {"name": "Drums", "audio": {"ins": 2, "outs": 2}, "midi": {"ins": 0, "outs": 0}},
        "graph": {
            "plugins": [
                {"format": "VST3", "uri": "/fake/plugin.vst3", "state": null}
            ],
            "connections": [
                {"from_node": {"type": "track_input"}, "from_port": 0, "to_node": {"type": "vst3_plugin", "plugin_index": 0}, "to_port": 0, "kind": "audio"}
            ]
        }
    });

    let actions = app.build_track_template_actions("MyDrums", &json);

    assert!(actions.iter().any(|a| matches!(
        a,
        Action::TrackLoadVst3Plugin {
            track_name,
            plugin_id,
            instance_id: Some(0),
            ..
        } if track_name == "MyDrums" && plugin_id == "/fake/plugin.vst3"
    )));

    assert!(matches!(
        actions.first(),
        Some(Action::TrackClearDefaultPassthrough { track_name }) if track_name == "MyDrums"
    ));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::TrackConnectPluginAudio {
            track_name,
            from_node,
            to_node,
            ..
        } if track_name == "MyDrums"
            && matches!(from_node, maolan_engine::message::PluginGraphNode::TrackInput)
            && matches!(to_node, maolan_engine::message::PluginGraphNode::Vst3PluginInstance(0))
    )));
}

#[test]
fn track_template_empty_routing_clears_default_passthrough() {
    let app = Maolan::default();
    let json = json!({
        "graph": {"plugins": [], "connections": [], "connectable_connections": []}
    });
    let actions = app.build_track_template_actions("Disconnected", &json);
    assert_eq!(actions.len(), 1);
    assert!(matches!(
        &actions[0],
        Action::TrackClearDefaultPassthrough { track_name } if track_name == "Disconnected"
    ));
}

#[test]
fn build_track_template_actions_resolves_clap_plugin_id() {
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state
            .clap_plugins
            .push(maolan_engine::clap::ClapPluginInfo {
                id: "com.example.drummachine".to_string(),
                path: "/usr/lib/clap/DrumMachine.clap::com.example.drummachine".to_string(),
                name: "Drum Machine".to_string(),
                capabilities: None,
            });
    }
    let json = json!({
        "track": {"name": "Drums", "audio": {"ins": 2, "outs": 2}, "midi": {"ins": 0, "outs": 0}},
        "graph": {
            "plugins": [
                {"format": "CLAP", "uri": "com.example.drummachine", "state": null}
            ],
            "connections": []
        }
    });

    let actions = app.build_track_template_actions("MyDrums", &json);

    assert!(actions.iter().any(|a| matches!(
        a,
        Action::TrackLoadClapPlugin {
            track_name,
            plugin_id,
            instance_id: Some(0),
            ..
        } if track_name == "MyDrums" && plugin_id == "com.example.drummachine"
    )));
}

#[test]
fn disabled_default_connections_json_detects_missing_child_outputs() {
    let mut folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 2, 2, 2);
    folder.is_folder = true;
    let mut child = crate::state::Track::new("Child".to_string(), 0.0, 2, 2, 2, 2);
    child.parent_track = Some("Folder".to_string());
    let tracks = vec![folder.clone(), child];
    let actual = vec![
        ConnectableConnection {
            from: ConnectableRef::ChildTrack("Child".to_string()),
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
            kind: Kind::Audio,
        },
        ConnectableConnection {
            from: ConnectableRef::ChildTrack("Child".to_string()),
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 2,
            kind: Kind::MIDI,
        },
    ];

    let disabled = Maolan::disabled_default_connections_json(&folder, &tracks, &actual);

    assert_eq!(disabled.len(), 2);
    assert!(disabled.iter().any(|d| {
        d["child"] == "Child" && d["from_port"] == 1 && d["to_port"] == 1 && d["kind"] == "audio"
    }));
    assert!(disabled.iter().any(|d| {
        d["child"] == "Child" && d["from_port"] == 1 && d["to_port"] == 3 && d["kind"] == "midi"
    }));
}

#[test]
fn apply_disabled_default_connections_generates_disconnect_actions() {
    let graph = json!({
        "disabled_default_connections": [
            {"child": "Child", "from_port": 0, "to_port": 0, "kind": "audio"},
            {"child": "Child", "from_port": 1, "to_port": 3, "kind": "midi"}
        ]
    });
    let mut actions = Vec::new();
    Maolan::apply_disabled_default_connections("Folder", &graph, &mut actions);

    assert_eq!(actions.len(), 2);
    assert!(matches!(
        actions[0],
        Action::TrackDisconnectAudio {
            ref track_name,
            ref from,
            from_port,
            ref to,
            to_port,
        } if track_name == "Folder"
            && from == &ConnectableRef::ChildTrack("Child".to_string())
            && from_port == 0
            && to == &ConnectableRef::TrackOutput
            && to_port == 0
    ));
    assert!(matches!(
        actions[1],
        Action::TrackDisconnectMidi {
            ref track_name,
            ref from,
            from_port,
            ref to,
            to_port,
        } if track_name == "Folder"
            && from == &ConnectableRef::ChildTrack("Child".to_string())
            && from_port == 1
            && to == &ConnectableRef::TrackOutput
            && to_port == 3
    ));
}

#[test]
fn connectable_only_graph_has_restore_payload() {
    // A folder whose only saved routing is inner connections (and
    // disabled defaults) must still be restored; graphs like this were
    // previously skipped because they have no plugin payload.
    let folder_graph = json!({
        "plugins": [],
        "connections": [],
        "connectable_connections": [
            {
                "from": {"type": "child_track", "name": "left 1"},
                "from_port": 0,
                "to": {"type": "track_output"},
                "to_port": 0,
                "kind": "audio"
            }
        ],
        "disabled_default_connections": [
            {"child": "right 1", "from_port": 0, "to_port": 0, "kind": "audio"}
        ]
    });
    assert!(Maolan::graph_has_connectable_restore_payload(&folder_graph));

    let empty_folder_graph = json!({
        "plugins": [],
        "connections": [],
        "connectable_connections": [],
        "disabled_default_connections": []
    });
    assert!(!Maolan::graph_has_connectable_restore_payload(
        &empty_folder_graph
    ));
}

#[test]
fn save_reuses_peak_file_after_legacy_adoption_and_clip_move() {
    let session_root = peak_test_root("peak_reuse");
    let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
    save_peak_test_session(&app, &session_root);

    let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
    let peaks_path = session_root.join(&rel);
    let sentinel = b"existing peak bytes must remain untouched";
    fs::write(&peaks_path, sentinel).expect("replace peaks with sentinel");
    fs::remove_file(Maolan::peak_cache_metadata_path(&peaks_path))
        .expect("remove metadata to simulate a legacy cache");

    save_peak_test_session(&app, &session_root);
    assert_eq!(fs::read(&peaks_path).expect("read legacy peaks"), sentinel);
    assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

    {
        let mut state = app.state.write().expect("state lock poisoned");
        let track = &mut state.tracks[0];
        track.name = "Renamed".to_string();
        track.audio.clips[0].start = 48_000;
    }
    save_peak_test_session(&app, &session_root);

    assert_eq!(fs::read(&peaks_path).expect("read moved peaks"), sentinel);
    let session: Value = serde_json::from_reader(
        File::open(session_root.join("main.json")).expect("open saved session"),
    )
    .expect("parse saved session");
    assert_eq!(session["tracks"][0]["audio"]["clips"][0]["peaks_file"], rel);

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn save_rewrites_peaks_when_source_changes() {
    let session_root = peak_test_root("peak_source_change");
    let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
    save_peak_test_session(&app, &session_root);

    let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
    let peaks_path = session_root.join(&rel);
    fs::write(session_root.join("audio/clip.wav"), b"replacement source").expect("replace source");
    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .peaks = Arc::new(vec![vec![[-0.8, 0.8]; 1024]]);

    save_peak_test_session(&app, &session_root);

    let saved: Value =
        serde_json::from_reader(File::open(&peaks_path).expect("open rewritten peaks"))
            .expect("parse rewritten peaks");
    assert_eq!(saved["peaks"][0][0], json!([-0.8_f32, 0.8_f32]));
    let metadata = Maolan::read_peak_cache_metadata(&peaks_path).expect("read peak metadata");
    assert_eq!(
        metadata.source_size,
        fs::metadata(session_root.join("audio/clip.wav"))
            .expect("source metadata")
            .len()
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn save_rewrites_peaks_when_algorithm_version_changes() {
    let session_root = peak_test_root("peak_algorithm_change");
    let app = app_with_peak_clip(&session_root, Arc::new(vec![vec![[-0.1, 0.1]; 1024]]));
    save_peak_test_session(&app, &session_root);

    let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
    let peaks_path = session_root.join(&rel);
    let mut metadata = Maolan::read_peak_cache_metadata(&peaks_path).expect("read metadata");
    metadata.algorithm_version += 1;
    Maolan::write_peak_cache_metadata(&peaks_path, &metadata).expect("write old metadata");
    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .peaks = Arc::new(vec![vec![[-0.6, 0.6]; 1024]]);

    save_peak_test_session(&app, &session_root);

    let saved: Value =
        serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
            .expect("parse regenerated peaks");
    assert_eq!(saved["peaks"][0][0], json!([-0.6_f32, 0.6_f32]));
    assert_eq!(
        Maolan::read_peak_cache_metadata(&peaks_path)
            .expect("read regenerated metadata")
            .algorithm_version,
        1
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn save_regenerates_missing_peak_file() {
    let session_root = peak_test_root("peak_missing");
    let app = app_with_peak_clip(&session_root, Arc::new(Vec::new()));
    let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.wav");
    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .peaks_file = Some(rel.clone());

    save_peak_test_session(&app, &session_root);

    let peaks_path = session_root.join(&rel);
    let saved: Value =
        serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
            .expect("parse regenerated peaks");
    assert_eq!(saved["peaks"][0].as_array().map(Vec::len), Some(2048));
    assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn save_regenerates_missing_peak_file_for_compressed_clip() {
    let session_root = peak_test_root("peak_missing_mp3");
    let app = app_with_peak_clip(&session_root, Arc::new(Vec::new()));
    let source_path = session_root.join("audio/clip.mp3");
    maolan_engine::audio_codec::encode_audio_to_file(
        &source_path,
        &[0.1; 2048],
        1,
        48_000,
        maolan_engine::audio_codec::AudioEncodeFormat::Mp3,
        maolan_engine::audio_codec::AudioDither::None,
    )
    .expect("write test MP3");
    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .name = "audio/clip.mp3".to_string();

    save_peak_test_session(&app, &session_root);

    let rel = Maolan::build_peak_file_rel("Track", 0, "audio/clip.mp3");
    let peaks_path = session_root.join(&rel);
    let saved: Value =
        serde_json::from_reader(File::open(&peaks_path).expect("open regenerated peaks"))
            .expect("parse regenerated peaks");
    assert!(!saved["peaks"][0].as_array().expect("peak bins").is_empty());
    assert!(Maolan::peak_cache_metadata_path(&peaks_path).is_file());

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn load_defers_track_set_parent_until_all_tracks_are_added() {
    // Session files list tracks in display order, which can place folder
    // children before their parent folder. The engine rejects TrackSetParent
    // when the parent does not exist yet, so every AddTrack must be queued
    // before any TrackSetParent, regardless of the saved track order.
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_parent_order_{unique}"));

    let app = Maolan::default();
    app.save(session_root.to_string_lossy().to_string())
        .expect("save session");

    let session_path = session_root.join("main.json");
    let mut session: serde_json::Value =
        serde_json::from_reader(File::open(&session_path).expect("open saved session"))
            .expect("parse saved session");
    session["tracks"] = json!([
        {
            "name": "Child",
            "armed": false,
            "muted": false,
            "soloed": false,
            "audio": {"ins": 1, "outs": 1, "clips": []},
            "midi": {"ins": 0, "outs": 0, "clips": []},
            "primary_audio_ins": 1,
            "primary_audio_outs": 1,
            "is_folder": false,
            "parent_track": "Folder",
            "input_monitor": [],
            "disk_monitor": [],
            "midi_input_monitor": [],
            "midi_disk_monitor": [],
            "midi_lane_channels": [],
            "automation_lanes": []
        },
        {
            "name": "Folder",
            "armed": false,
            "muted": false,
            "soloed": false,
            "audio": {"ins": 0, "outs": 2, "clips": []},
            "midi": {"ins": 0, "outs": 0, "clips": []},
            "primary_audio_ins": 0,
            "primary_audio_outs": 2,
            "is_folder": true,
            "parent_track": null,
            "input_monitor": [],
            "disk_monitor": [],
            "midi_input_monitor": [],
            "midi_disk_monitor": [],
            "midi_lane_channels": [],
            "automation_lanes": []
        }
    ]);
    serde_json::to_writer(
        File::create(&session_path).expect("create session file"),
        &session,
    )
    .expect("write session file");

    let mut restored = Maolan::default();
    let actions = restored
        .load_restore_actions(session_root.to_string_lossy().to_string())
        .expect("load session");

    let add_child = actions
        .iter()
        .position(|a| matches!(a, Action::AddTrack { name, .. } if name == "Child"));
    let add_folder = actions
        .iter()
        .position(|a| matches!(a, Action::AddTrack { name, .. } if name == "Folder"));
    let set_parent = actions.iter().position(|a| {
        matches!(
            a,
            Action::TrackSetParent {
                track_name,
                parent_name: Some(parent),
            } if track_name == "Child" && parent == "Folder"
        )
    });
    let (Some(add_child), Some(add_folder), Some(set_parent)) = (add_child, add_folder, set_parent)
    else {
        panic!("expected AddTrack and TrackSetParent restore actions");
    };
    assert!(
        add_folder < set_parent,
        "parent folder must be added before the child is parented"
    );
    assert!(
        add_child < set_parent,
        "child track must be added before it is parented"
    );

    fs::remove_dir_all(&session_root).expect("cleanup temp session");
}

#[test]
fn midi_editor_view_mode_roundtrips() {
    let mode = crate::message::MidiEditorViewMode::DrumGrid;
    let json = serde_json::to_value(mode).unwrap();
    assert_eq!(json, serde_json::json!("drumgrid"));
    let back: crate::message::MidiEditorViewMode = serde_json::from_value(json).unwrap();
    assert!(matches!(back, crate::message::MidiEditorViewMode::DrumGrid));
}
