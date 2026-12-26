use super::*;

fn iodelay_state(enabled: bool) -> Arc<RwLock<crate::state::StateData>> {
    let state = Arc::new(RwLock::new(crate::state::StateData::default()));
    state.write().expect("state lock poisoned").iodelay_section =
        serde_json::json!({"enabled": enabled, "gain": 1.0, "measurement_added": true});
    state
}

#[test]
fn iodelay_calibration_button_requires_resolved_report_and_does_not_drag() {
    use maolan_engine::mtdm::{IoDelayReport, IoDelayStatus};
    let state = iodelay_state(true);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor = Graph::iodelay_calibrate_rect(&state.read().unwrap(), bounds, 0).center();
    for resolved in [false, true] {
        if resolved {
            state.write().unwrap().iodelay_reports.insert(
                0,
                IoDelayReport {
                    status: IoDelayStatus::Resolved,
                    delay_frames: 1217.574,
                    error: 0.004,
                    inverted: false,
                    final_report: false,
                },
            );
        }
        let action = graph
            .update(
                &mut GraphState::default(),
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(cursor),
            )
            .expect("button click");
        let message = action_message(action).0;
        if resolved {
            assert!(matches!(
                message,
                Some(Message::Request(EngineAction::IoDelayCalibrate {
                    measurement_id: 0
                }))
            ));
        } else {
            assert!(message.is_none());
        }
        assert!(state.read().unwrap().moving_track.is_none());
    }
}

#[test]
fn iodelay_readout_shows_total_and_extra_latency_in_samples_and_ms() {
    use maolan_engine::mtdm::{IoDelayReport, IoDelayStatus};
    let mut data = StateData {
        hw_sample_rate_hz: 48_000,
        iodelay_engine_input_latency_frames: 200,
        iodelay_engine_output_latency_frames: 300,
        ..Default::default()
    };
    data.iodelay_reports.insert(
        0,
        IoDelayReport {
            status: IoDelayStatus::Resolved,
            delay_frames: 1200.0,
            error: 0.004,
            inverted: false,
            final_report: false,
        },
    );

    assert_eq!(
        Graph::iodelay_readout(&data, 0),
        "In total: 600.000 samples\nIn extra: 400.000 samples\nOut total: 600.000 samples\nOut extra: 300.000 samples"
    );

    data.iodelay_section["units"] = "ms".into();
    assert_eq!(
        Graph::iodelay_readout(&data, 0),
        "In total: 12.500 ms\nIn extra: 8.333 ms\nOut total: 12.500 ms\nOut extra: 6.250 ms"
    );

    data.iodelay_engine_input_latency_frames = 700;
    assert!(Graph::iodelay_readout(&data, 0).contains("In extra: -2.083 ms"));
}

#[test]
fn iodelay_unit_button_toggles_units_without_dragging() {
    let state = iodelay_state(true);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let cursor = Graph::iodelay_unit_rect(&state.read().unwrap(), bounds).center();

    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor),
        )
        .expect("unit button click");

    assert!(matches!(
        action_message(action).0,
        Some(Message::ToggleIoDelayUnit)
    ));
    assert!(state.read().unwrap().moving_track.is_none());
}

#[test]
fn iodelay_box_rect_sits_left_of_hw_out_panel() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let rect = Graph::iodelay_box_rect(&StateData::default(), bounds, false);
    assert_eq!(rect.width, Graph::IO_DELAY_W);
    assert_eq!(rect.height, Graph::IO_DELAY_H);
    // 10px gap to the left of the hw:out side panel (width FOLDER_HW_WIDTH).
    assert_eq!(rect.x + rect.width + 10.0, bounds.width - 70.0);
    // Vertically centered.
    assert_eq!(rect.y, (600.0 - Graph::IO_DELAY_H) / 2.0);
}

#[test]
fn iodelay_ports_sit_on_left_and_right_box_edges() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let state = StateData::default();
    let measurement = Graph::iodelay_box_rect(&state, bounds, false);
    let generator = Graph::iodelay_box_rect(&state, bounds, true);
    assert_eq!(
        Graph::iodelay_port_pos(&state, bounds, true),
        Point::new(measurement.x, measurement.y + measurement.height / 2.0)
    );
    assert_eq!(
        Graph::iodelay_port_pos(&state, bounds, false),
        Point::new(
            generator.x + generator.width,
            generator.y + generator.height / 2.0
        )
    );
}

#[test]
fn iodelay_port_kind_is_audio() {
    let state = iodelay_state(true);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let data = state.read().expect("state lock poisoned");
    for is_input in [true, false] {
        let hover = Hovering::Port {
            track_idx: IO_DELAY_ID.to_string(),
            port_idx: 0,
            is_input,
        };
        assert_eq!(graph.get_port_kind(&data, &hover), Some(Kind::Audio));
    }
}

fn press_and_release(
    graph: &Graph,
    press_at: Point,
    release_at: Point,
    bounds: Rectangle,
) -> (Option<Message>, event::Status) {
    let press = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(press_at),
        )
        .expect("press action");
    let (press_message, press_status) = action_message(press);
    assert!(press_message.is_none());
    assert_eq!(press_status, event::Status::Captured);

    let release = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(release_at),
        )
        .expect("release action");
    action_message(release)
}

#[test]
fn update_drag_from_iodelay_output_to_track_input_connects() {
    let state = iodelay_state(true);
    let track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
    state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let out_pos = Graph::iodelay_port_pos(&StateData::default(), bounds, false);

    let press = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(out_pos),
        )
        .expect("press action");
    let (press_message, press_status) = action_message(press);
    assert!(press_message.is_none());
    assert_eq!(press_status, event::Status::Captured);
    {
        let data = state.read().expect("state lock poisoned");
        let conn = data.connecting.as_ref().expect("connecting after press");
        assert_eq!(conn.from_track, IO_DELAY_ID);
        assert_eq!(conn.from_port, 0);
        assert_eq!(conn.kind, Kind::Audio);
        assert!(!conn.is_input);
    }

    let data = state.read().expect("state lock poisoned");
    let track = data
        .tracks
        .iter()
        .find(|t| t.name == "Track")
        .expect("track");
    let input_pos =
        Graph::track_port_position(track, 0, track.position, Graph::track_box_size(track));
    drop(data);

    let release = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(input_pos),
        )
        .expect("release action");
    let (message, _status) = action_message(release);
    assert!(
        matches!(
            &message,
            Some(Message::Request(EngineAction::Connect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            })) if from_track == IO_DELAY_ID
                && *from_port == 0
                && to_track == "Track"
                && *to_port == 0
                && *kind == Kind::Audio
        ),
        "expected iodelay -> track Connect, got {message:?}"
    );
}

#[test]
fn update_drag_from_track_output_to_iodelay_input_connects() {
    let state = iodelay_state(true);
    let track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
    state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let in_pos = Graph::iodelay_port_pos(&StateData::default(), bounds, true);

    let data = state.read().expect("state lock poisoned");
    let track = data
        .tracks
        .iter()
        .find(|t| t.name == "Track")
        .expect("track");
    let output_pos =
        Graph::track_output_port_position(track, 0, track.position, Graph::track_box_size(track));
    drop(data);

    let (message, _status) = press_and_release(&graph, output_pos, in_pos, bounds);
    assert!(
        matches!(
            &message,
            Some(Message::Request(EngineAction::Connect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            })) if from_track == "Track"
                && *from_port == 0
                && to_track == IO_DELAY_ID
                && *to_port == 0
                && *kind == Kind::Audio
        ),
        "expected track -> iodelay Connect, got {message:?}"
    );
}

#[test]
fn update_drag_from_iodelay_input_to_track_output_connects() {
    let state = iodelay_state(true);
    let track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
    state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let in_pos = Graph::iodelay_port_pos(&StateData::default(), bounds, true);

    let data = state.read().expect("state lock poisoned");
    let track = data
        .tracks
        .iter()
        .find(|t| t.name == "Track")
        .expect("track");
    let output_pos =
        Graph::track_output_port_position(track, 0, track.position, Graph::track_box_size(track));
    drop(data);

    let (message, _status) = press_and_release(&graph, in_pos, output_pos, bounds);
    assert!(
        matches!(
            &message,
            Some(Message::Request(EngineAction::Connect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            })) if from_track == "Track"
                && *from_port == 0
                && to_track == IO_DELAY_ID
                && *to_port == 0
                && *kind == Kind::Audio
        ),
        "expected track -> iodelay Connect, got {message:?}"
    );
}

#[test]
fn update_drag_from_iodelay_output_to_midi_input_is_rejected() {
    let state = iodelay_state(true);
    let track = crate::state::Track::new("MidiTrack".to_string(), 0.0, 1, 1, 1, 0);
    state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let out_pos = Graph::iodelay_port_pos(&StateData::default(), bounds, false);

    let data = state.read().expect("state lock poisoned");
    let track = data
        .tracks
        .iter()
        .find(|t| t.name == "MidiTrack")
        .expect("track");
    let midi_flat = track.primary_audio_ins();
    assert_eq!(Graph::track_port_kind(track, midi_flat, true), Kind::MIDI);
    let midi_pos = Graph::track_port_position(
        track,
        midi_flat,
        track.position,
        Graph::track_box_size(track),
    );
    drop(data);

    let (message, _status) = press_and_release(&graph, out_pos, midi_pos, bounds);
    assert!(
        !matches!(
            message,
            Some(Message::Request(EngineAction::Connect { .. }))
        ),
        "MIDI drop must not produce a Connect action"
    );
}

#[test]
fn update_press_on_iodelay_port_does_nothing_when_disabled() {
    let state = iodelay_state(false);
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let out_pos = Graph::iodelay_port_pos(&StateData::default(), bounds, false);

    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(out_pos),
        )
        .expect("action");
    let (_message, _status) = action_message(action);
    let data = state.read().expect("state lock poisoned");
    assert!(data.connecting.is_none());
}
#[test]
fn iodelay_hardware_ports_connect_in_both_drag_directions() {
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    for reverse in [false, true] {
        for output in [false, true] {
            let state = iodelay_state(true);
            {
                let mut data = state.write().unwrap();
                data.hw_in = Some(crate::state::HW { channels: 2 });
                data.hw_out = Some(crate::state::HW { channels: 2 });
                data.shift = true;
            }
            let graph = Graph::new_with_focus(state, None, None);
            let node = Graph::iodelay_port_pos(&StateData::default(), bounds, !output);
            let hw = Point::new(if output { 730.0 } else { 70.0 }, 410.0);
            let (start, end) = if reverse { (hw, node) } else { (node, hw) };
            let (message, _) = press_and_release(&graph, start, end, bounds);
            let Some(Message::Request(EngineAction::Connect {
                from_track,
                from_port,
                to_track,
                to_port,
                kind,
            })) = message
            else {
                panic!("expected one audio connection: {message:?}");
            };
            assert_eq!(kind, Kind::Audio);
            if output {
                assert_eq!(
                    (from_track.as_str(), from_port, to_track.as_str(), to_port),
                    (IO_DELAY_ID, 0, HW_OUT_ID, 1)
                );
            } else {
                assert_eq!(
                    (from_track.as_str(), from_port, to_track.as_str(), to_port),
                    (HW_IN_ID, 1, IO_DELAY_ID, 0)
                );
            }
        }
    }
}

#[test]
fn iodelay_connection_curve_can_be_selected_and_disconnected() {
    let state = iodelay_state(true);
    {
        let mut data = state.write().unwrap();
        data.hw_in = Some(crate::state::HW { channels: 1 });
        data.connections.push(crate::state::Connection {
            from_track: HW_IN_ID.into(),
            from_port: 0,
            to_track: IO_DELAY_ID.into(),
            to_port: 0,
            kind: Kind::Audio,
        });
    }
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let start = Point::new(70.0, 320.0);
    let end = Graph::iodelay_port_pos(&StateData::default(), bounds, true);
    let cursor = Point::new((start.x + end.x) / 2.0, (start.y + end.y) / 2.0);
    let action = graph
        .update(
            &mut GraphState::default(),
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(cursor),
        )
        .expect("click action");
    assert!(matches!(
        action_message(action).0,
        Some(Message::ConnectionViewSelectConnection(0))
    ));
    let actions = crate::connections::selection::track_disconnect_actions(
        &state.read().unwrap(),
        &[0].into_iter().collect(),
    );
    assert!(
        matches!(&actions[0], EngineAction::Disconnect { from_track, to_track, .. }
            if from_track == HW_IN_ID && to_track == IO_DELAY_ID)
    );
}
#[test]
fn dragging_iodelay_moves_its_ports_and_marks_position_changed() {
    let state = iodelay_state(true);
    state.write().unwrap().hw_out = Some(crate::state::HW { channels: 1 });
    let graph = Graph::new_with_focus(state.clone(), None, None);
    let bounds = Rectangle::new(Point::ORIGIN, Size::new(800.0, 600.0));
    let rect = Graph::iodelay_box_rect(&state.read().unwrap(), bounds, true);
    let press_at = Point::new(rect.x + 30.0, rect.y + 20.0);
    let moved_to = Point::new(330.0, 120.0);
    let mut graph_state = GraphState::default();
    let press = graph
        .update(
            &mut graph_state,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(press_at),
        )
        .expect("press");
    assert_eq!(action_message(press).1, event::Status::Captured);
    assert!(state.read().unwrap().connecting.is_none());
    graph
        .update(
            &mut graph_state,
            &Event::Mouse(mouse::Event::CursorMoved { position: moved_to }),
            bounds,
            mouse::Cursor::Available(moved_to),
        )
        .expect("move");
    let release = graph
        .update(
            &mut graph_state,
            &Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
            bounds,
            mouse::Cursor::Available(moved_to),
        )
        .expect("release");
    assert!(matches!(
        action_message(release).0,
        Some(Message::ConnectionPositionsChanged)
    ));
    let output = {
        let data = state.read().unwrap();
        assert!(data.moving_track.is_none());
        assert_eq!(
            Graph::iodelay_box_rect(&data, bounds, true).position(),
            Point::new(300.0, 100.0)
        );
        let measurement = Graph::iodelay_box_rect(&data, bounds, false);
        assert_eq!(
            Graph::iodelay_port_pos(&data, bounds, true),
            Point::new(measurement.x, measurement.y + measurement.height / 2.0)
        );
        let generator = Graph::iodelay_box_rect(&data, bounds, true);
        let output = Graph::iodelay_port_pos(&data, bounds, false);
        assert_eq!(
            output,
            Point::new(
                generator.x + generator.width,
                generator.y + generator.height / 2.0
            )
        );
        output
    };
    let (message, _) = press_and_release(&graph, output, Point::new(730.0, 320.0), bounds);
    assert!(
        matches!(message, Some(Message::Request(EngineAction::Connect {
            from_track, to_track, ..
        })) if from_track == IO_DELAY_ID && to_track == HW_OUT_ID)
    );
}
