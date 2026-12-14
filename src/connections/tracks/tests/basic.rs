use super::*;

#[test]
fn fixed_hardware_and_focused_track_ports_remain_pickable_at_any_zoom() {
    for zoom in [0.05, 0.25, 1.0, 4.0, 20.0] {
        for focused in [false, true] {
            for input in [true, false] {
                for offset in [0.0, 20.0] {
                    let mut data = crate::state::StateData {
                        connections_zoom: zoom,
                        connections_zoom_anchor: Some(Point::new(234.0, 172.0)),
                        hw_in: Some(crate::state::HW { channels: 2 }),
                        hw_out: Some(crate::state::HW { channels: 2 }),
                        ..Default::default()
                    };
                    if focused {
                        data.tracks
                            .push(crate::state::Track::new("Synth".into(), 0.0, 2, 2, 0, 0));
                    }
                    let bounds = Rectangle::new(Point::new(20.0, 30.0), Size::new(800.0, 600.0));
                    let y = Graph::folder_input_port_y(0, 2, bounds.height);
                    let x = if input {
                        FOLDER_HW_WIDTH
                    } else {
                        bounds.width - FOLDER_HW_WIDTH
                    };
                    let shared = Arc::new(RwLock::new(data));
                    let graph = Graph::new_with_focus(
                        shared.clone(),
                        focused.then(|| "Synth".into()),
                        None,
                    );
                    let _ = graph.update(
                        &mut GraphState::default(),
                        &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                        bounds,
                        mouse::Cursor::Available(Point::new(bounds.x + x + offset, bounds.y + y)),
                    );
                    let state = shared.read().unwrap();
                    assert_eq!(
                        state.connecting.is_some(),
                        offset == 0.0,
                        "zoom={zoom}, focused={focused}, input={input}, offset={offset}"
                    );
                    if let Some(connection) = &state.connecting {
                        assert_eq!(connection.is_input, !input);
                        assert_eq!(
                            connection.from_track,
                            if input { HW_IN_ID } else { HW_OUT_ID }
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn midi_box_width_clamps_to_range() {
    assert_eq!(Graph::midi_box_width("A"), 90.0_f32.min(360.0));

    let long_label = "a".repeat(100);
    assert_eq!(Graph::midi_box_width(&long_label), 360.0);
}

#[test]
fn midi_box_width_calculates_correctly() {
    let w1 = Graph::midi_box_width("Hello");
    assert!((90.0..=360.0).contains(&w1));

    let w2 = Graph::midi_box_width("012345678901234567890123456789");
    assert!(w2 >= w1);
}

#[test]
fn trim_label_to_width_truncates_correctly() {
    let trimmed = Graph::trim_label_to_width("Hello World Test", 100.0);
    assert!(trimmed.len() <= 13);

    assert_eq!(Graph::trim_label_to_width("Short", 500.0), "Short");

    assert_eq!(Graph::trim_label_to_width("Test", 5.0), "");
}

#[test]
fn trim_label_to_width_handles_edge_cases() {
    assert_eq!(Graph::trim_label_to_width("", 100.0), "");
    assert_eq!(Graph::trim_label_to_width("X", 0.0), "");
}

#[test]
fn track_port_kind_for_inputs() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 1, 2, 1);
    let primary = track.primary_audio_ins();

    if primary > 0 {
        assert_eq!(Graph::track_port_kind(&track, 0, true), Kind::Audio);
    }

    if track.midi.ins > 0 && primary < usize::MAX {
        let midi_port = primary;
        assert_eq!(Graph::track_port_kind(&track, midi_port, true), Kind::MIDI);
    }
}

#[test]
fn track_port_kind_for_outputs() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 1, 2, 1);
    let primary = track.primary_audio_outs();

    if primary > 0 {
        assert_eq!(Graph::track_port_kind(&track, 0, false), Kind::Audio);
    }
}

#[test]
fn track_auxiliary_inputs_are_on_top_and_outputs_on_bottom() {
    let mut track = crate::state::Track::new("test".to_string(), 0.0, 4, 4, 0, 0);
    track.primary_audio_ins = 2;
    track.primary_audio_outs = 2;
    let size = Graph::track_box_size(&track);
    let pos = track.position;

    for port in 2..4 {
        assert_eq!(Graph::track_port_position(&track, port, pos, size).y, pos.y);
        assert_eq!(
            Graph::track_output_port_position(&track, port, pos, size).y,
            pos.y + size.height
        );
    }
}

#[test]
fn connection_port_index_for_midi() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 1, 2, 1);

    let midi_in_flat = Graph::connection_port_index(&track, Kind::MIDI, 0, true);
    assert!(midi_in_flat >= track.primary_audio_ins());

    let midi_out_flat = Graph::connection_port_index(&track, Kind::MIDI, 0, false);
    assert!(midi_out_flat >= track.primary_audio_outs());
}

#[test]
fn connection_port_index_for_audio() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 0, 2, 0);

    assert_eq!(
        Graph::connection_port_index(&track, Kind::Audio, 0, true),
        0
    );
    assert_eq!(
        Graph::connection_port_index(&track, Kind::Audio, 1, true),
        1
    );
}

#[test]
fn track_box_size_preserves_width_and_port_gap() {
    let track_few = crate::state::Track::new("few".to_string(), 0.0, 1, 0, 1, 0);
    let size_few = Graph::track_box_size(&track_few);
    assert_eq!(size_few.width, Graph::TRACK_NODE_WIDTH);
    assert_eq!(size_few.height, Graph::TRACK_NODE_HEIGHT);

    let track_many = crate::state::Track::new("many".to_string(), 0.0, 1, 16, 0, 0);
    let size_many = Graph::track_box_size(&track_many);
    assert_eq!(size_many.width, Graph::TRACK_NODE_WIDTH);
    assert_eq!(size_many.height, 187.0);
    let port_spacing = size_many.height / 17.0;
    assert!(
        port_spacing - crate::consts::connections_plugins::AUDIO_PORT_RADIUS * 2.0
            >= crate::consts::connections_plugins::MIN_PORT_GAP
    );
}

#[test]
fn track_port_to_engine_index_audio() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 0, 2, 0);
    let (kind, idx) = Graph::track_port_to_engine_index(&track, 0, true);
    assert_eq!(kind, Kind::Audio);
    assert_eq!(idx, 0);
}

#[test]
fn track_port_to_engine_index_midi() {
    let track = crate::state::Track::new("test".to_string(), 0.0, 2, 1, 2, 1);
    let (kind, idx) = Graph::track_port_to_engine_index(&track, 2, true);
    assert_eq!(kind, Kind::MIDI);
    assert_eq!(idx, 0);
}

#[test]
fn midi_device_label_uses_cached_label() {
    let mut data = crate::state::StateData::default();
    data.midi_hw_labels
        .insert("/dev/midi0".to_string(), "MIDI Keyboard".to_string());

    assert_eq!(
        Graph::midi_device_label(&data, "/dev/midi0"),
        "MIDI Keyboard"
    );
}

#[test]
fn midi_device_label_fallback_to_basename() {
    let data = crate::state::StateData::default();
    assert_eq!(Graph::midi_device_label(&data, "/dev/midi0"), "midi0");
}

#[test]
fn update_clicking_track_body_selects_and_moves_track() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    let track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
    let click = Point::new(track.position.x + 5.0, track.position.y + 5.0);
    state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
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
    assert_eq!(
        data.moving_track
            .as_ref()
            .map(|moving| moving.track_idx.as_str()),
        Some("Track")
    );
    match &data.connection_view_selection {
        ConnectionViewSelection::Tracks(selected) => assert!(selected.contains("Track")),
        other => panic!("unexpected selection: {other:?}"),
    }
}

#[test]
fn update_double_clicking_hw_in_opens_hw_input_ports_view() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    state.write().expect("state lock poisoned").hw_in = Some(crate::state::HW { channels: 1 });
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor = mouse::Cursor::Available(Point::new(20.0, 20.0));

    let first = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("first action");
    let (first_message, first_status) = action_message(first);
    assert!(first_message.is_none());
    assert_eq!(first_status, event::Status::Captured);

    let second = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("second action");
    let (second_message, second_status) = action_message(second);
    assert!(matches!(
        second_message,
        Some(Message::OpenHwPorts { input: true })
    ));
    assert_eq!(second_status, event::Status::Ignored);
}

#[test]
fn update_double_clicking_hw_out_opens_hw_output_ports_view() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    state.write().expect("state lock poisoned").hw_out = Some(crate::state::HW { channels: 1 });
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor = mouse::Cursor::Available(Point::new(780.0, 20.0));

    let first = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("first action");
    let (first_message, first_status) = action_message(first);
    assert!(first_message.is_none());
    assert_eq!(first_status, event::Status::Captured);

    let second = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("second action");
    let (second_message, second_status) = action_message(second);
    assert!(matches!(
        second_message,
        Some(Message::OpenHwPorts { input: false })
    ));
    assert_eq!(second_status, event::Status::Ignored);
}

#[cfg(unix)]
#[test]
fn update_double_clicking_hw_in_with_jack_opens_jack_connections_view() {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    {
        let mut data = state.write().expect("state lock poisoned");
        data.hw_in = Some(crate::state::HW { channels: 1 });
        data.selected_backend = crate::state::AudioBackendOption::Jack;
    }
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor = mouse::Cursor::Available(Point::new(20.0, 20.0));

    let first = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("first action");
    let (first_message, first_status) = action_message(first);
    assert!(first_message.is_none());
    assert_eq!(first_status, event::Status::Captured);

    let second = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            cursor,
        )
        .expect("second action");
    let (second_message, second_status) = action_message(second);
    assert!(matches!(second_message, Some(Message::OpenJackConnections)));
    assert_eq!(second_status, event::Status::Ignored);
}
