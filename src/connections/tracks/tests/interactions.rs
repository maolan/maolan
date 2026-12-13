use super::*;

fn test_plugin_graph_plugin(instance_id: usize) -> PluginGraphPlugin {
    PluginGraphPlugin {
        node: PluginGraphNode::Vst3PluginInstance(instance_id),
        instance_id,
        format: "vst3".into(),
        uri: "/test/plugin.vst3".into(),
        plugin_id: "test".into(),
        name: "Test Plugin".into(),
        main_audio_inputs: 2,
        main_audio_outputs: 2,
        audio_inputs: 2,
        audio_outputs: 2,
        midi_inputs: 0,
        midi_outputs: 0,
        state: None,
        bypassed: false,
    }
}

#[test]
fn update_clicking_plugin_port_starts_plugin_connecting() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    {
        let mut data = state.write().expect("state lock poisoned");
        let folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 0, 2, 0);
        data.tracks.push(folder);
        data.connections_folder = Some("Folder".to_string());
        data.plugin_graph_track = Some("Folder".to_string());
        data.plugin_graph_plugins.push(test_plugin_graph_plugin(7));
    }
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let port_pos = {
        let data = state.read().expect("state lock poisoned");
        let plugin = &data.plugin_graph_plugins[0];
        let pos = Graph::plugin_node_position(&data, plugin, 0, bounds);
        Graph::plugin_port_position(plugin, pos, 0, true).unwrap()
    };
    let cursor = mouse::Cursor::Available(port_pos);

    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("action");

    let (message, status) = action_message(action);
    assert!(message.is_none());
    assert_eq!(status, event::Status::Captured);
    let data = state.read().expect("state lock poisoned");
    let conn = data.plugin_graph_connecting.as_ref().expect("connecting");
    assert_eq!(conn.from_node, PluginGraphNode::Vst3PluginInstance(7));
    assert_eq!(conn.from_port, 0);
    assert!(conn.is_input);
    assert_eq!(conn.kind, Kind::Audio);
}

#[test]
fn update_clicking_plugin_body_selects_and_moves_plugin() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    {
        let mut data = state.write().expect("state lock poisoned");
        let folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 0, 2, 0);
        data.tracks.push(folder);
        data.connections_folder = Some("Folder".to_string());
        data.plugin_graph_track = Some("Folder".to_string());
        data.plugin_graph_plugins.push(test_plugin_graph_plugin(7));
    }
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let click = {
        let data = state.read().expect("state lock poisoned");
        let plugin = &data.plugin_graph_plugins[0];
        let pos = Graph::plugin_node_position(&data, plugin, 0, bounds);
        Point::new(pos.x + 10.0, pos.y + 20.0)
    };
    let cursor = mouse::Cursor::Available(click);

    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("action");

    let (message, status) = action_message(action);
    assert!(message.is_none());
    assert_eq!(status, event::Status::Captured);
    let data = state.read().expect("state lock poisoned");
    assert!(data.plugin_graph_selected_plugins.contains(&7));
    assert_eq!(
        data.plugin_graph_moving_plugin
            .as_ref()
            .map(|moving| moving.instance_id),
        Some(7)
    );
}

#[test]
fn releasing_child_output_on_folder_output_creates_folder_connection() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor_pos = {
        let mut data = state.write().expect("state lock poisoned");
        let mut folder = crate::state::Track::new("folder".to_string(), 0.0, 2, 2, 0, 0);
        folder.is_folder = true;
        let mut synth = crate::state::Track::new("Synth".to_string(), 0.0, 2, 2, 0, 0);
        synth.parent_track = Some("folder".to_string());
        data.tracks.push(folder);
        data.tracks.push(synth);
        data.connections_folder = Some("folder".to_string());
        data.plugin_graph_track = Some("folder".to_string());
        data.connecting = Some(Connecting {
            from_track: "Synth".to_string(),
            from_port: 0,
            kind: Kind::Audio,
            point: Point::new(100.0, 100.0),
            is_input: false,
        });
        Graph::folder_output_port_position(&data.tracks[0], 0, bounds, FOLDER_HW_WIDTH)
    };

    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor_pos),
        )
        .expect("action");

    let (message, _status) = action_message(action);
    assert!(matches!(
        message,
        Some(Message::Request(EngineAction::TrackConnectAudio {
            track_name,
            from,
            from_port: 0,
            to,
            to_port: 0,
        })) if track_name == "folder"
            && from == ConnectableRef::ChildTrack("Synth".to_string())
            && to == ConnectableRef::TrackOutput
    ));
}

#[test]
fn releasing_folder_input_on_folder_output_creates_internal_passthrough() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor_pos = {
        let mut data = state.write().expect("state lock poisoned");
        let mut folder = crate::state::Track::new("folder".to_string(), 0.0, 2, 2, 0, 0);
        folder.is_folder = true;
        data.tracks.push(folder);
        data.connections_folder = Some("folder".to_string());
        data.plugin_graph_track = Some("folder".to_string());
        data.connecting = Some(Connecting {
            from_track: HW_IN_ID.to_string(),
            from_port: 0,
            kind: Kind::Audio,
            point: Point::new(100.0, 100.0),
            is_input: false,
        });
        Graph::folder_output_port_position(&data.tracks[0], 0, bounds, FOLDER_HW_WIDTH)
    };

    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor_pos),
        )
        .expect("action");

    let (message, _status) = action_message(action);
    assert!(matches!(
        message,
        Some(Message::Request(EngineAction::TrackConnectAudio {
            track_name,
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
        })) if track_name == "folder"
    ));
}

#[test]
fn releasing_viewed_track_output_on_its_input_creates_internal_passthrough() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor_pos = {
        let mut data = state.write().expect("state lock poisoned");
        data.tracks.push(crate::state::Track::new(
            "Synth".to_string(),
            0.0,
            2,
            2,
            0,
            0,
        ));
        data.plugin_graph_track = Some("Synth".to_string());
        data.connecting = Some(Connecting {
            from_track: "Synth".to_string(),
            from_port: 0,
            kind: Kind::Audio,
            point: Point::new(100.0, 100.0),
            is_input: false,
        });
        let track = &data.tracks[0];
        Graph::track_port_position(track, 0, track.position, Graph::track_box_size(track))
    };

    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor_pos),
        )
        .expect("action");

    let (message, _status) = action_message(action);
    assert!(matches!(
        message,
        Some(Message::Request(EngineAction::TrackConnectAudio {
            track_name,
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
        })) if track_name == "Synth"
    ));
}

#[test]
fn releasing_child_track_input_on_its_output_creates_child_internal_passthrough() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor_pos = {
        let mut data = state.write().expect("state lock poisoned");
        let mut folder = crate::state::Track::new("folder".to_string(), 0.0, 2, 2, 0, 0);
        folder.is_folder = true;
        let mut synth = crate::state::Track::new("Synth".to_string(), 0.0, 2, 2, 0, 0);
        synth.parent_track = Some("folder".to_string());
        data.tracks.push(folder);
        data.tracks.push(synth);
        data.connections_folder = Some("folder".to_string());
        data.plugin_graph_track = Some("folder".to_string());
        data.connecting = Some(Connecting {
            from_track: "Synth".to_string(),
            from_port: 0,
            kind: Kind::Audio,
            point: Point::new(100.0, 100.0),
            is_input: true,
        });
        let track = &data.tracks[1];
        Graph::track_output_port_position(track, 0, track.position, Graph::track_box_size(track))
    };

    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor_pos),
        )
        .expect("action");

    let (message, _status) = action_message(action);
    assert!(matches!(
        message,
        Some(Message::Request(EngineAction::TrackConnectAudio {
            track_name,
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
        })) if track_name == "Synth"
    ));
}

#[test]
fn plugin_graph_connection_actions_batches_shift_plugin_to_track_output() {
    let mut data = crate::state::StateData::default();
    let folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 2, 0, 0);
    data.tracks.push(folder);
    data.plugin_graph_track = Some("Folder".to_string());
    data.connections_folder = Some("Folder".to_string());
    data.shift = true;
    data.plugin_graph_plugins.push(test_plugin_graph_plugin(7));

    let state = Arc::new(RwLock::new(data));
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .plugin_graph_connection_actions(
            &state.read().expect("state lock poisoned"),
            PluginGraphNode::Vst3PluginInstance(7),
            0,
            PluginGraphNode::TrackOutput,
            0,
            Kind::Audio,
        )
        .expect("action");

    let message = action_message(action).0.expect("message");
    match message {
        Message::RequestBatch(actions) => {
            assert_eq!(actions.len(), 2);
            assert!(
                actions
                    .iter()
                    .all(|a| matches!(a, EngineAction::TrackConnectPluginAudio { .. }))
            );
        }
        other => panic!("expected RequestBatch, got {other:?}"),
    }
}

#[test]
fn connectable_connection_actions_batches_shift_plugin_to_track_output() {
    let mut data = crate::state::StateData::default();
    let folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 2, 0, 0);
    data.tracks.push(folder);
    data.plugin_graph_track = Some("Folder".to_string());
    data.connections_folder = Some("Folder".to_string());
    data.shift = true;
    data.plugin_graph_plugins.push(test_plugin_graph_plugin(7));

    let state = Arc::new(RwLock::new(data));
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .connectable_connection_actions(
            &state.read().expect("state lock poisoned"),
            ConnectableRef::Vst3Plugin(7),
            0,
            ConnectableRef::TrackOutput,
            0,
            Kind::Audio,
        )
        .expect("action");

    let message = action_message(action).0.expect("message");
    match message {
        Message::RequestBatch(actions) => {
            assert_eq!(actions.len(), 2);
            assert!(
                actions
                    .iter()
                    .all(|a| matches!(a, EngineAction::TrackConnectAudio { .. }))
            );
        }
        other => panic!("expected RequestBatch, got {other:?}"),
    }
}

#[test]
fn shift_folder_output_connection_uses_folder_port_count_not_hardware() {
    let mut data = crate::state::StateData::default();
    let mut folder = crate::state::Track::new("Folder".to_string(), 0.0, 2, 2, 0, 0);
    folder.is_folder = true;
    let mut child = crate::state::Track::new("Synth".to_string(), 0.0, 2, 2, 0, 0);
    child.parent_track = Some("Folder".to_string());
    data.tracks.push(folder);
    data.tracks.push(child);
    data.plugin_graph_track = Some("Folder".to_string());
    data.connections_folder = Some("Folder".to_string());
    data.hw_out = Some(crate::state::HW { channels: 32 });
    data.shift = true;

    let state = Arc::new(RwLock::new(data));
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .connectable_connection_actions(
            &state.read().expect("state lock poisoned"),
            ConnectableRef::ChildTrack("Synth".to_string()),
            0,
            ConnectableRef::TrackOutput,
            0,
            Kind::Audio,
        )
        .expect("action");

    let message = action_message(action).0.expect("message");
    match message {
        Message::RequestBatch(actions) => {
            assert_eq!(actions.len(), 2);
            assert!(actions.iter().all(|action| matches!(
                action,
                EngineAction::TrackConnectAudio {
                    track_name,
                    from,
                    to,
                    ..
                } if track_name == "Folder"
                    && from == &ConnectableRef::ChildTrack("Synth".to_string())
                    && to == &ConnectableRef::TrackOutput
            )));
        }
        other => panic!("expected RequestBatch, got {other:?}"),
    }
}

#[test]
fn shift_plugin_connection_ignores_sidechain_outputs() {
    let mut data = crate::state::StateData::default();
    let folder = crate::state::Track::new("Folder".to_string(), 0.0, 4, 4, 0, 0);
    data.tracks.push(folder);
    data.plugin_graph_track = Some("Folder".to_string());
    data.connections_folder = Some("Folder".to_string());
    data.shift = true;
    let mut plugin = test_plugin_graph_plugin(8);
    plugin.main_audio_outputs = 2;
    plugin.audio_outputs = 4;
    data.plugin_graph_plugins.push(plugin);

    let state = Arc::new(RwLock::new(data));
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let action = graph
        .plugin_graph_connection_actions(
            &state.read().expect("state lock poisoned"),
            PluginGraphNode::Vst3PluginInstance(8),
            0,
            PluginGraphNode::TrackOutput,
            0,
            Kind::Audio,
        )
        .expect("action");

    let message = action_message(action).0.expect("message");
    match message {
        Message::RequestBatch(actions) => assert_eq!(actions.len(), 2),
        other => panic!("expected RequestBatch, got {other:?}"),
    }
}
