use super::*;

#[test]
fn clip_plugin_snapshot_preserves_existing_vst3_state_blob() {
    let previous = json!({
        "plugins": [{
            "format": "VST3",
            "uri": "/tmp/test.vst3",
            "state": {"bytes": [1, 2, 3]}
        }],
        "connections": []
    });
    let plugins = vec![maolan_engine::message::PluginGraphPlugin {
        node: maolan_engine::message::PluginGraphNode::Vst3PluginInstance(0),
        instance_id: 0,
        format: "VST3".to_string(),
        uri: "/tmp/test.vst3".to_string(),
        plugin_id: "plugin-id".to_string(),
        name: "Test".to_string(),
        main_audio_inputs: 2,
        main_audio_outputs: 2,
        audio_inputs: 2,
        audio_outputs: 2,
        midi_inputs: 0,
        midi_outputs: 0,
        state: None,
        bypassed: false,
    }];

    let snapshot = Maolan::plugin_graph_snapshot_to_json(Some(&previous), &plugins, &[]);
    assert_eq!(snapshot["plugins"][0]["state"], json!({"bytes": [1, 2, 3]}));
}

#[cfg(unix)]
#[test]
fn plugin_graph_saved_state_from_json_reads_plugin_slot_by_index() {
    let graph = json!({
        "plugins": [
            {
                "format": "VST3",
                "uri": "/plugins/one.vst3",
                "state": {
                    "plugin_id": "one",
                    "component_state": [1, 2],
                    "controller_state": [3]
                }
            },
            {
                "format": "VST3",
                "uri": "/plugins/two.vst3",
                "state": {
                    "plugin_id": "two",
                    "component_state": [9],
                    "controller_state": []
                }
            }
        ],
        "connections": []
    });

    let state = Maolan::plugin_graph_saved_state_from_json::<maolan_engine::vst3::Vst3PluginState>(
        Some(&graph),
        1,
    )
    .expect("saved state");

    assert_eq!(state.plugin_id, "two");
    assert_eq!(state.component_state, vec![9]);
    assert!(state.controller_state.is_empty());
}

#[cfg(unix)]
#[test]
fn plugin_graph_json_with_saved_plugin_state_updates_only_target_plugin() {
    let graph = json!({
        "plugins": [
            {
                "format": "VST3",
                "uri": "/plugins/one.vst3",
                "state": {
                    "plugin_id": "one",
                    "component_state": [1],
                    "controller_state": []
                }
            },
            {
                "format": "VST3",
                "uri": "/plugins/two.vst3",
                "state": {
                    "plugin_id": "two",
                    "component_state": [2],
                    "controller_state": []
                }
            }
        ],
        "connections": []
    });

    let updated = Maolan::plugin_graph_json_with_saved_plugin_state(
        Some(&graph),
        1,
        json!({
            "plugin_id": "two",
            "component_state": [7, 8],
            "controller_state": [6]
        }),
    )
    .expect("updated graph");

    assert_eq!(
        updated["plugins"][0]["state"]["component_state"],
        json!([1])
    );
    assert_eq!(
        updated["plugins"][1]["state"]["component_state"],
        json!([7, 8])
    );
    assert_eq!(
        updated["plugins"][1]["state"]["controller_state"],
        json!([6])
    );
}

#[test]
fn plugin_connect_response_updates_active_plugin_graph_immediately() {
    let mut app = Maolan::default();
    app.state
        .write()
        .expect("state lock poisoned")
        .plugin_graph_track = Some("Synth".to_string());

    let _ = app.update(Message::Response(Ok(Action::TrackConnectPluginAudio {
        track_name: "Synth".to_string(),
        from_node: maolan_engine::message::PluginGraphNode::TrackInput,
        from_port: 0,
        to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
        to_port: 0,
    })));

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(state.plugin_graph_connections.len(), 1);
    assert_eq!(
        state.plugin_graph_connections[0].from_node,
        maolan_engine::message::PluginGraphNode::TrackInput
    );
    assert_eq!(
        state.plugin_graph_connections[0].to_node,
        maolan_engine::message::PluginGraphNode::TrackOutput
    );
    assert_eq!(
        state.message,
        "Connected Synth track input:0 -> track output:0"
    );
}

#[test]
fn plugin_disconnect_response_updates_active_plugin_graph_immediately() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.plugin_graph_track = Some("Synth".to_string());
        state
            .plugin_graph_connections
            .push(maolan_engine::message::PluginGraphConnection {
                from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                from_port: 0,
                to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
                to_port: 0,
                kind: Kind::Audio,
            });
        let plugin_graph_connections = state.plugin_graph_connections.clone();
        state
            .plugin_graphs_by_track
            .insert("Synth".to_string(), (Vec::new(), plugin_graph_connections));
    }

    let _ = app.update(Message::Response(Ok(Action::TrackDisconnectPluginAudio {
        track_name: "Synth".to_string(),
        from_node: maolan_engine::message::PluginGraphNode::TrackInput,
        from_port: 0,
        to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
        to_port: 0,
    })));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.plugin_graph_connections.is_empty());
    assert_eq!(
        state.message,
        "Disconnected Synth track input:0 -> track output:0"
    );
}

#[test]
fn rewrite_plugin_state_paths_updates_absolute_path_to_relative() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let session_root = std::env::temp_dir().join(format!("maolan_rewrite_test_{unique}"));
    let data_dir = session_root.join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let external = session_root.join("external.wav");
    fs::write(&external, b"dummy").unwrap();

    let mut copied = HashMap::new();
    copied.insert(external.clone(), "data/external.wav".to_string());

    let state = json!(
        session_root
            .join("external.wav")
            .to_string_lossy()
            .to_string()
    );
    let rewritten = Maolan::rewrite_plugin_state_paths(&state, &session_root, &copied);
    assert_eq!(rewritten, json!("data/external.wav"));

    let _ = fs::remove_dir_all(&session_root);
}

#[test]
fn collected_modeler_state_paths_survive_session_relocation() {
    let root = PathBuf::from("/sessions/Sons of Hell");
    let relocated = PathBuf::from("/relocated/Sons of Hell");
    let header = b"maolan-modeler-state-v0.3.0\n";
    let mut payload = json!({
        "NAMPath": root.join("data/model.nam"),
        "IRPath": root.join("data/cab.wav"),
        "NAMPicturePath": root.join("data/amp picture"),
        "IRPicturePath": root.join("data/cab picture"),
        "NAMTone3000Ref": "https://www.tone3000.com/api/v1/models/804527/download/model.nam",
        "NAMDisplayName": "Marshall \"JMP-1\"",
        "params": {"Input": 0.0}
    });
    let mut copied = HashMap::new();
    for name in ["model.nam", "cab.wav", "amp picture", "cab picture"] {
        copied.insert(root.join("data").join(name), format!("data/{name}"));
    }
    let mut bytes = header.to_vec();
    bytes.extend(serde_json::to_vec(&payload).unwrap());
    let state = json!({"bytes": bytes});
    let saved = Maolan::rewrite_plugin_state_paths(&state, &root, &copied);
    let saved_bytes = Maolan::clap_state_from_json(&saved).unwrap().bytes;
    assert!(saved_bytes.starts_with(header));
    for (key, name) in [
        ("NAMPath", "model.nam"),
        ("IRPath", "cab.wav"),
        ("NAMPicturePath", "amp picture"),
        ("IRPicturePath", "cab picture"),
    ] {
        payload[key] = json!(format!("data/{name}"));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&saved_bytes[header.len()..]).unwrap(),
        payload
    );
    let restored = Maolan::clap_state_from_json_resolved(&saved, &relocated).unwrap();
    assert!(restored.bytes.starts_with(header));
    for key in ["NAMPath", "IRPath", "NAMPicturePath", "IRPicturePath"] {
        payload[key] = json!(relocated.join(payload[key].as_str().unwrap()));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&restored.bytes[header.len()..]).unwrap(),
        payload
    );
}

#[test]
fn connectable_ref_to_json_maps_plugin_ids_to_indices() {
    let mut id_to_index = std::collections::HashMap::new();
    id_to_index.insert(42usize, 2usize);

    assert_eq!(
        Maolan::connectable_ref_to_json(&ConnectableRef::TrackInput, &id_to_index),
        Some(json!({"type": "track_input"}))
    );
    assert_eq!(
        Maolan::connectable_ref_to_json(
            &ConnectableRef::ChildTrack("Child".to_string()),
            &id_to_index
        ),
        Some(json!({"type": "child_track", "name": "Child"}))
    );
    assert_eq!(
        Maolan::connectable_ref_to_json(&ConnectableRef::ClapPlugin(42), &id_to_index),
        Some(json!({"type": "clap_plugin", "plugin_index": 2}))
    );
    assert_eq!(
        Maolan::connectable_ref_to_json(&ConnectableRef::ClapPlugin(99), &id_to_index),
        None
    );
}

#[test]
fn connectable_ref_from_json_resolves_plugin_indices_to_ids() {
    let mut index_to_id = std::collections::HashMap::new();
    index_to_id.insert(2usize, 42usize);

    assert_eq!(
        Maolan::connectable_ref_from_json(&json!({"type": "track_input"}), &index_to_id),
        Some(ConnectableRef::TrackInput)
    );
    assert_eq!(
        Maolan::connectable_ref_from_json(
            &json!({"type": "child_track", "name": "Child"}),
            &index_to_id
        ),
        Some(ConnectableRef::ChildTrack("Child".to_string()))
    );
    assert_eq!(
        Maolan::connectable_ref_from_json(
            &json!({"type": "clap_plugin", "plugin_index": 2}),
            &index_to_id
        ),
        Some(ConnectableRef::ClapPlugin(42))
    );
    assert_eq!(
        Maolan::connectable_ref_from_json(
            &json!({"type": "clap_plugin", "plugin_index": 99}),
            &index_to_id
        ),
        None
    );
}

#[test]
fn connectable_connection_to_json_skips_unknown_plugin_ids() {
    let id_to_index = std::collections::HashMap::new();
    let child_plugin = ConnectableConnection {
        from: ConnectableRef::ChildTrack("Child".to_string()),
        from_port: 0,
        to: ConnectableRef::ClapPlugin(7),
        to_port: 1,
        kind: Kind::Audio,
    };

    assert_eq!(
        Maolan::connectable_connection_to_json(&child_plugin, &id_to_index),
        None
    );
}

#[test]
fn is_user_connectable_connection_detects_child_plugin_edges() {
    let child_plugin = ConnectableConnection {
        from: ConnectableRef::ChildTrack("Child".to_string()),
        from_port: 0,
        to: ConnectableRef::ClapPlugin(0),
        to_port: 0,
        kind: Kind::Audio,
    };
    let track_io = ConnectableConnection {
        from: ConnectableRef::TrackInput,
        from_port: 0,
        to: ConnectableRef::TrackOutput,
        to_port: 0,
        kind: Kind::Audio,
    };
    let track_to_plugin = ConnectableConnection {
        from: ConnectableRef::TrackInput,
        from_port: 0,
        to: ConnectableRef::ClapPlugin(0),
        to_port: 0,
        kind: Kind::Audio,
    };
    let plugin_to_track = ConnectableConnection {
        from: ConnectableRef::ClapPlugin(0),
        from_port: 0,
        to: ConnectableRef::TrackOutput,
        to_port: 0,
        kind: Kind::Audio,
    };
    let plugin_to_plugin = ConnectableConnection {
        from: ConnectableRef::ClapPlugin(0),
        from_port: 0,
        to: ConnectableRef::Vst3Plugin(1),
        to_port: 0,
        kind: Kind::Audio,
    };

    assert!(Maolan::is_user_connectable_connection(&child_plugin));
    assert!(!Maolan::is_user_connectable_connection(&track_io));
    assert!(Maolan::is_user_connectable_connection(&track_to_plugin));
    assert!(Maolan::is_user_connectable_connection(&plugin_to_track));
    assert!(Maolan::is_user_connectable_connection(&plugin_to_plugin));
}

#[test]
#[cfg(unix)]
fn kind_json_roundtrip_rejects_unknown_values() {
    assert_eq!(
        Maolan::kind_from_json(&Maolan::kind_to_json(Kind::Audio)),
        Some(Kind::Audio)
    );
    assert_eq!(
        Maolan::kind_from_json(&Maolan::kind_to_json(Kind::MIDI)),
        Some(Kind::MIDI)
    );
    assert_eq!(
        Maolan::kind_from_json(&Value::String("other".to_string())),
        None
    );
    assert_eq!(
        Maolan::kind_from_json(&Value::String("Audio".to_string())),
        Some(Kind::Audio)
    );
    assert_eq!(
        Maolan::kind_from_json(&Value::String("MIDI".to_string())),
        Some(Kind::MIDI)
    );
}

#[test]
#[cfg(unix)]
fn plugin_node_from_json_with_runtime_nodes_maps_only_matching_runtime_formats() {
    let runtime_nodes = vec![
        PluginGraphNode::Lv2PluginInstance(10),
        PluginGraphNode::ClapPluginInstance(11),
    ];

    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(
            &json!({"type": "plugin", "plugin_index": 0}),
            &runtime_nodes
        ),
        Some(PluginGraphNode::Lv2PluginInstance(10))
    );
    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(
            &json!({"type": "clap_plugin", "plugin_index": 1}),
            &runtime_nodes
        ),
        Some(PluginGraphNode::ClapPluginInstance(11))
    );
    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(
            &json!({"type": "plugin", "plugin_index": 1}),
            &runtime_nodes
        ),
        None
    );
    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(
            &json!({"type": "clap_plugin", "plugin_index": 0}),
            &runtime_nodes
        ),
        None
    );
    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(&json!("TrackInput"), &runtime_nodes),
        Some(PluginGraphNode::TrackInput)
    );
    assert_eq!(
        Maolan::plugin_node_from_json_with_runtime_nodes(&json!("TrackOutput"), &runtime_nodes),
        Some(PluginGraphNode::TrackOutput)
    );
}

#[test]
#[cfg(unix)]
fn plugin_graph_snapshot_resolves_portable_clap_plugin_id() {
    let graph = json!({
        "plugins": [{
            "format": "CLAP",
            "uri": "rs.maolan.synth",
            "state": null
        }],
        "connections": [{
            "from_node": {"type": "clap_plugin", "plugin_index": 0},
            "from_port": 0,
            "to_node": {"type": "track_output"},
            "to_port": 0,
            "kind": "audio"
        }]
    });
    let clap_plugins = vec![maolan_engine::clap::ClapPluginInfo {
        id: "rs.maolan.synth".to_string(),
        name: "Maolan Synth".to_string(),
        path: "/home/meka/.clap/Maolan.clap::rs.maolan.synth".to_string(),
        capabilities: None,
    }];

    let (plugins, connections) =
        Maolan::plugin_graph_snapshot_from_json(Some(&graph), &[], &[], &clap_plugins, &[]);

    assert_eq!(plugins.len(), 1);
    assert_eq!(
        plugins[0].uri,
        "/home/meka/.clap/Maolan.clap::rs.maolan.synth"
    );
    assert_eq!(plugins[0].plugin_id, "rs.maolan.synth");
    assert_eq!(plugins[0].name, "Maolan Synth");
    assert_eq!(connections.len(), 1);
    assert_eq!(
        connections[0].from_node,
        PluginGraphNode::ClapPluginInstance(0)
    );
    assert_eq!(connections[0].to_node, PluginGraphNode::TrackOutput);
}

#[test]
#[cfg(unix)]
fn plugin_node_to_json_serializes_track_and_plugin_nodes() {
    let mut id_to_index = std::collections::HashMap::new();
    id_to_index.insert(7usize, 2usize);

    assert_eq!(
        Maolan::plugin_node_to_json(&PluginGraphNode::TrackInput, &id_to_index),
        Some(json!({"type":"track_input"}))
    );
    assert_eq!(
        Maolan::plugin_node_to_json(&PluginGraphNode::TrackOutput, &id_to_index),
        Some(json!({"type":"track_output"}))
    );
    #[cfg(unix)]
    assert_eq!(
        Maolan::plugin_node_to_json(&PluginGraphNode::Lv2PluginInstance(7), &id_to_index),
        Some(json!({"type":"plugin","plugin_index":2}))
    );
    assert_eq!(
        Maolan::plugin_node_to_json(&PluginGraphNode::Vst3PluginInstance(7), &id_to_index),
        Some(json!({"type":"vst3_plugin","plugin_index":2}))
    );
    assert_eq!(
        Maolan::plugin_node_to_json(&PluginGraphNode::ClapPluginInstance(7), &id_to_index),
        Some(json!({"type":"clap_plugin","plugin_index":2}))
    );
}
