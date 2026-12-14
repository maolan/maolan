use super::*;

#[test]
fn group_clip_resize_applies_to_all_selected_clips() {
    let (mut app, delta, initial_a, initial_b) = group_resize_app(false);

    let _ = app.update(Message::ClipResizeStart(
        maolan_engine::kind::Kind::Audio,
        "a".to_string(),
        0,
        true,
    ));
    let _ = app.update(Message::MouseMoved(
        maolan_widgets::iced::mouse::Event::CursorMoved {
            position: maolan_widgets::iced::Point::new(100.0, 0.0),
        },
    ));
    let _ = app.update(Message::MouseReleased);

    let state = app.state.read().expect("state lock poisoned");
    let a = &state.tracks[0].audio.clips[0];
    let b = &state.tracks[1].audio.clips[0];
    assert_eq!(a.start, 1000, "right-side resize keeps starts");
    assert_eq!(b.start, 2000);
    assert_eq!(
        a.length,
        (initial_a + delta).min(48_000),
        "dragged clip resized by the mouse delta"
    );
    assert_eq!(
        b.length,
        (initial_b + delta).min(48_000),
        "the other selected clip resized by the same delta"
    );
}

#[test]
fn group_clip_stretch_scales_all_selected_clips() {
    let (mut app, delta, initial_a, initial_b) = group_resize_app(true);

    let _ = app.update(Message::ClipResizeStart(
        maolan_engine::kind::Kind::Audio,
        "a".to_string(),
        0,
        true,
    ));
    let _ = app.update(Message::MouseMoved(
        maolan_widgets::iced::mouse::Event::CursorMoved {
            position: maolan_widgets::iced::Point::new(100.0, 0.0),
        },
    ));
    let _ = app.update(Message::MouseReleased);

    let state = app.state.read().expect("state lock poisoned");
    let a = &state.tracks[0].audio.clips[0];
    let b = &state.tracks[1].audio.clips[0];
    let ratio = (initial_a + delta) as f32 / initial_a as f32;
    assert_eq!(a.length, initial_a + delta);
    assert_eq!(
        b.length,
        (initial_b as f32 * ratio).round() as usize,
        "the other selected clip stretched by the same ratio"
    );
}

#[test]
fn zoom_and_scroll_messages_clamp_and_update_positions() {
    let mut app = Maolan {
        size: Size::new(800.0, 600.0),
        ui: UiState {
            zoom_visible_bars: 8.0,
            editor_scroll_origin_samples: 10_000.0,
            ..Default::default()
        },
        ..Maolan::default()
    };

    let _ = app.update(Message::ZoomSliderChanged(0.0));
    assert_eq!(app.ui.zoom_visible_bars, MIN_ZOOM_VISIBLE_BARS);
    assert!(app.ui.editor_scroll_x >= 0.0 && app.ui.editor_scroll_x <= 1.0);

    app.ui.zoom_visible_bars = 8.0;
    let _ = app.update(Message::TimelineZoomByScroll(1.0));
    assert!(app.ui.zoom_visible_bars < 8.0);
    let zoomed_in = app.ui.zoom_visible_bars;
    let _ = app.update(Message::TimelineZoomByScroll(-1.0));
    assert!(app.ui.zoom_visible_bars > zoomed_in);

    app.ui.zoom_visible_bars = MAX_ZOOM_VISIBLE_BARS;
    let _ = app.update(Message::TimelineZoomByScroll(-1.0));
    assert!(app.ui.zoom_visible_bars > MAX_ZOOM_VISIBLE_BARS);

    app.ui.zoom_visible_bars = MIN_ZOOM_VISIBLE_BARS;
    let _ = app.update(Message::TimelineZoomByScroll(1.0));
    assert_eq!(app.ui.zoom_visible_bars, MIN_ZOOM_VISIBLE_BARS);

    let _ = app.update(Message::EditorScrollXChanged(2.0));
    assert_eq!(app.ui.editor_scroll_x, 1.0);

    let _ = app.update(Message::EditorScrollYChanged(-1.0));
    assert_eq!(app.ui.editor_scroll_y, 0.0);

    let _ = app.update(Message::MixerScrollXChanged(0.25));
    assert_eq!(app.ui.mixer_scroll_x, 0.25);
}

#[test]
fn editor_scroll_pixels_updates_scroll_origin() {
    let mut app = Maolan::default();
    let pps = app.pixels_per_sample();
    let _ = app.update(Message::EditorScrollXPixels(1000.0));
    let expected = (1000.0_f32 / pps).clamp(0.0, app.editor_max_scroll_samples());
    assert!(
        (app.ui.editor_scroll_origin_samples - expected).abs() < 1.0,
        "absolute pixel offset converts to the shared sample origin"
    );
    assert!((app.ui.editor_scroll_x - app.editor_scroll_relative_x()).abs() < f32::EPSILON);

    let _ = app.update(Message::EditorScrollXPixels(-20.0));
    assert!(
        app.ui.editor_scroll_origin_samples >= 0.0,
        "negative offsets clamp to the session start"
    );
}

#[test]
fn clip_resize_handle_hover_clears_on_exit() {
    use maolan_engine::kind::Kind;
    let mut app = Maolan::default();
    let hover = |hovered: bool, track: &str, clip: usize| Message::ClipResizeHandleHover {
        kind: Kind::Audio,
        track_idx: track.to_string(),
        clip_idx: clip,
        is_right_side: false,
        hovered,
    };

    let _ = app.update(hover(true, "a", 0));
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .hovered_clip_resize_handle
            .is_some(),
        "hovering a resize edge flags the handle"
    );

    // Leaving the edge zone clears the flag, so the pointer shape can no
    // longer promise a resize when the press would move the clip.
    let _ = app.update(hover(false, "a", 0));
    assert!(
        app.state
            .read()
            .expect("state lock poisoned")
            .hovered_clip_resize_handle
            .is_none(),
        "leaving the edge zone clears the flag"
    );

    // Exiting a different clip's handle must not clear the active hover.
    let _ = app.update(hover(true, "a", 1));
    let _ = app.update(Message::ClipResizeHandleHover {
        kind: Kind::Audio,
        track_idx: "b".to_string(),
        clip_idx: 3,
        is_right_side: true,
        hovered: false,
    });
    let flagged = app
        .state
        .read()
        .expect("state lock poisoned")
        .hovered_clip_resize_handle
        .clone();
    assert_eq!(
        flagged,
        Some(("a".to_string(), 1, Kind::Audio, false)),
        "a foreign hover-exit keeps the current flag"
    );
}

#[test]
fn resize_cursor_zone_matches_widget_press_zone() {
    let mut app = Maolan {
        size: maolan_widgets::iced::Size::new(1200.0, 800.0),
        ..Maolan::default()
    };
    app.ui.zoom_visible_bars = 1.0;
    // Read zoom-derived values before taking the write guard:
    // `pixels_per_sample` locks the state itself and the lock is not
    // reentrant.
    let pps = app.pixels_per_sample();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
        a.audio.clips.push(crate::state::AudioClip {
            id: "wide".to_string(),
            name: "wide.wav".to_string(),
            start: 48_000,
            length: 96_000,
            offset: 0,
            ..Default::default()
        });
        // Drawn ~20 px wide: 8 px zones at each edge leave a middle
        // strip for moving.
        a.audio.clips.push(crate::state::AudioClip {
            id: "narrow".to_string(),
            name: "narrow.wav".to_string(),
            start: 480_000,
            length: (20.0 / pps) as usize,
            offset: 0,
            ..Default::default()
        });
        state.tracks.push(a);
    }
    let (y, wide_left, narrow_left) = {
        let state = app.state.read().expect("state lock poisoned");
        let track = &state.tracks[0];
        (
            track.lane_top(maolan_engine::kind::Kind::Audio, 0) + 2.0,
            48_000.0 * pps,
            480_000.0 * pps,
        )
    };
    let hover_at = |app: &mut Maolan, x: f32| {
        let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
            x, y,
        )));
        app.state
            .read()
            .expect("state lock poisoned")
            .hovered_clip_resize_handle
            .clone()
    };
    let audio = maolan_engine::kind::Kind::Audio;

    // 7 px inside the edge: inside the shared 8 px zone. The widget's
    // press zone used to be 5 px, so this exact spot showed the resize
    // cursor but moved the clip.
    assert_eq!(
        hover_at(&mut app, wide_left + 7.0),
        Some(("a".to_string(), 0, audio, false))
    );
    assert_eq!(
        hover_at(&mut app, wide_left + 9.0),
        None,
        "outside the 8 px zone the cursor must not promise a resize"
    );
    // Narrow clip: the zones clamp so the middle stays grabbable for
    // moving and both edges still resize.
    assert_eq!(
        hover_at(&mut app, narrow_left + 7.0),
        Some(("a".to_string(), 1, audio, false))
    );
    assert_eq!(
        hover_at(&mut app, narrow_left + 10.0),
        None,
        "the middle strip of a narrow clip promises a move"
    );
    assert_eq!(
        hover_at(&mut app, narrow_left + 13.0),
        Some(("a".to_string(), 1, audio, true))
    );
    // The zone is half-open like the widget's mouse areas: the pixel at
    // exactly `edge + 8` must not promise a resize the press won't
    // capture.
    assert_eq!(
        hover_at(&mut app, wide_left + 8.0),
        None,
        "the boundary pixel belongs to the move zone"
    );
}

#[test]
fn overlap_hover_follows_topmost_clip() {
    let mut app = Maolan {
        size: maolan_widgets::iced::Size::new(1200.0, 800.0),
        ..Maolan::default()
    };
    app.ui.zoom_visible_bars = 1.0;
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
        a.audio.clips.push(crate::state::AudioClip {
            id: "bottom".to_string(),
            name: "bottom.wav".to_string(),
            start: 48_000,
            length: 96_000,
            offset: 0,
            ..Default::default()
        });
        // Drawn on top of (and fully covering) the first clip.
        a.audio.clips.push(crate::state::AudioClip {
            id: "top".to_string(),
            name: "top.wav".to_string(),
            start: 48_000,
            length: 500_000,
            offset: 0,
            ..Default::default()
        });
        state.tracks.push(a);
    }
    let pps = app.pixels_per_sample();
    let (lane_top, lane_h, left, hidden_right) = {
        let state = app.state.read().expect("state lock poisoned");
        let track = &state.tracks[0];
        (
            track.lane_top(maolan_engine::kind::Kind::Audio, 0),
            track
                .lane_layout()
                .lane_height_for(maolan_engine::kind::Kind::Audio, 0),
            48_000.0 * pps,
            144_000.0 * pps,
        )
    };
    let audio = maolan_engine::kind::Kind::Audio;
    // iced routes the press to the topmost widget; the hover answer must
    // be identical in both halves of the lane, otherwise the cursor can
    // promise a resize that actually moves the clip.
    for y in [lane_top + 2.0, lane_top + lane_h - 2.0] {
        let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
            hidden_right - 7.0,
            y,
        )));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle,
            None,
            "inside the top clip's body the cursor must not promise a resize"
        );
        let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
            left + 7.0,
            y,
        )));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle,
            Some(("a".to_string(), 1, audio, false)),
            "a shared edge resizes the topmost clip"
        );
    }
}

#[test]
fn overlapping_recording_responses_preserve_supplied_fades() {
    let mut app = Maolan::default();
    app.state
        .write()
        .unwrap()
        .tracks
        .push(crate::state::Track::new(
            "takes".to_string(),
            0.0,
            1,
            1,
            0,
            0,
        ));
    for (index, (start, length, fade)) in [
        (384_007, 382_976, 240),
        (384_000, 382_976, 240),
        (384_000, 62_983, 240),
        (480_000, 200_000, 960),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = app.update(Message::Response(Ok(Action::AddClip {
            clip_id: format!("take-{index}"),
            name: format!("audio/take-{index}.wav"),
            track_name: "takes".to_string(),
            start,
            length,
            offset: 0,
            input_channel: 0,
            muted: false,
            reversed: false,
            groove: None,
            gain_db: 0.0,
            peaks_file: None,
            kind: Kind::Audio,
            fade_enabled: true,
            fade_in_samples: fade,
            fade_out_samples: fade,
            source_name: None,
            source_offset: None,
            source_length: None,
            preview_name: None,
            pitch_correction_points: vec![],
            pitch_correction_frame_likeness: None,
            pitch_correction_inertia_ms: None,
            pitch_correction_formant_compensation: None,
            pitch_correction_detector: Default::default(),
            pitch_correction_mode: Default::default(),
            plugin_graph_json: None,
        })));
    }
    let state = app.state.read().unwrap();
    let clips = &state.tracks[0].audio.clips;
    assert_eq!(clips.len(), 4);
    for (clip, expected) in clips.iter().zip([240, 240, 240, 960]) {
        assert_eq!(clip.fade_in_samples, expected);
        assert_eq!(clip.fade_out_samples, expected);
    }
}

#[test]
fn fade_resize_clamps_enabled_fades_to_minimum() {
    use maolan_widgets::iced::Point;
    let mut app = Maolan::default();
    let mut track = crate::state::Track::new("t".into(), 0.0, 1, 1, 0, 0);
    track.audio.clips.push(crate::state::AudioClip {
        name: "enabled.wav".into(),
        start: 0,
        length: 10_000,
        fade_enabled: true,
        fade_in_samples: 100,
        ..Default::default()
    });
    track.audio.clips.push(crate::state::AudioClip {
        name: "disabled.wav".into(),
        start: 20_000,
        length: 10_000,
        fade_enabled: false,
        fade_in_samples: 100,
        ..Default::default()
    });
    app.state.write().unwrap().tracks.push(track);

    let drag_fade_in_to_zero = |app: &mut Maolan, clip_idx: usize| {
        // Each drag starts from the same cursor anchor; MouseMoved updates
        // state.cursor, so reset it before every FadeResizeStart.
        app.state.write().unwrap().cursor = Point::new(1000.0, 0.0);
        let _ = app.update(Message::FadeResizeStart {
            kind: Kind::Audio,
            track_idx: "t".to_string(),
            clip_idx,
            is_fade_out: false,
        });
        // Far to the left of the 1000 px start: without the minimum this
        // would compute to 0 samples.
        let _ = app.update(Message::MouseMoved(
            maolan_widgets::iced::mouse::Event::CursorMoved {
                position: Point::new(0.0, 0.0),
            },
        ));
    };

    drag_fade_in_to_zero(&mut app, 0);
    {
        let state = app.state.read().unwrap();
        assert_eq!(
            state.tracks[0].audio.clips[0].fade_in_samples,
            maolan_engine::message::DEFAULT_FADE_SAMPLES,
            "an enabled fade cannot be dragged below the minimum"
        );
    }

    drag_fade_in_to_zero(&mut app, 1);
    let state = app.state.read().unwrap();
    assert_eq!(
        state.tracks[0].audio.clips[1].fade_in_samples, 0,
        "a disabled fade is not forced to the minimum"
    );
}

#[test]
fn marquee_selects_visible_folder_order_in_both_drag_directions() {
    use maolan_widgets::iced::Point;
    for reverse in [false, true] {
        let mut app = Maolan::default();
        let pps = app.pixels_per_sample().max(1.0e-6);
        let mut folder = crate::state::Track::new("folder".into(), 0.0, 0, 0, 0, 0);
        folder.is_folder = true;
        folder.folder_open = true;
        let folder_height = folder.folder_content_height();
        let make_track = |name: &str| {
            let mut track = crate::state::Track::new(name.into(), 0.0, 2, 2, 0, 0);
            track.audio.clips.push(crate::state::AudioClip {
                start: 0,
                length: 48_000,
                input_channel: 1,
                ..Default::default()
            });
            track
        };
        let other = make_track("other");
        let other_height = other.height;
        let target = make_track("target");
        let mut child = make_track("child");
        child.parent_track = Some("folder".into());
        let child_height = child.height;
        {
            let mut state = app.state.write().unwrap();
            state.view = crate::state::View::Workspace;
            state.tracks = vec![folder, other, target, child];
            let first = Point::new(1.0, folder_height + 5.0);
            let last = Point::new(
                (48_000.0 * pps).max(12.0) - 1.0,
                folder_height + child_height + other_height - 5.0,
            );
            state.clip_marquee_start = Some(if reverse { last } else { first });
            state.clip_marquee_end = Some(if reverse { first } else { last });
        }
        let _ = app.update(Message::MouseReleased);
        let state = app.state.read().unwrap();
        let selected: std::collections::HashSet<_> = state
            .selected_clips
            .iter()
            .map(|clip| clip.track_idx.as_str())
            .collect();
        assert_eq!(
            selected,
            std::collections::HashSet::from(["child", "other"])
        );
    }
}

#[test]
fn marquee_endpoint_uses_editor_coordinates_without_global_mouse_drift() {
    use maolan_widgets::iced::{Point, mouse};
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().unwrap();
        state.view = crate::state::View::Workspace;
        state.mouse_left_down = true;
        state.clip_marquee_start = Some(Point::new(10.0, 20.0));
        state.clip_marquee_end = state.clip_marquee_start;
    }
    let end = Point::new(80.0, 180.0);
    let _ = app.update(Message::EditorMouseMoved(end));
    let _ = app.update(Message::MouseMoved(mouse::Event::CursorMoved {
        position: Point::new(400.0, 500.0),
    }));
    assert_eq!(app.state.read().unwrap().clip_marquee_end, Some(end));
}

#[test]
fn midi_drag_creates_file_after_release_below_closed_folder() {
    use maolan_widgets::iced::{Point, mouse};
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("maolan_midi_drag_{unique}"));
    let mut app = Maolan {
        session_dir: Some(root.clone()),
        ..Maolan::default()
    };
    let mut folder = crate::state::Track::new("folder".into(), 0.0, 0, 0, 0, 0);
    folder.is_folder = true;
    folder.folder_open = false;
    let y = folder.folder_content_height() + 10.0;
    let mut child = crate::state::Track::new("hidden".into(), 0.0, 2, 2, 0, 0);
    child.parent_track = Some("folder".into());
    let midi = crate::state::Track::new("Drums".into(), 0.0, 0, 2, 1, 0);
    {
        let mut state = app.state.write().unwrap();
        state.view = crate::state::View::Workspace;
        state.tracks = vec![folder, child, midi];
    }
    let start = Point::new(10.0, y);
    let end = Point::new(100.0, y);
    let _ = app.update(Message::EditorMouseMoved(start));
    let _ = app.update(Message::MousePressed(mouse::Button::Right));
    let _ = app.update(Message::EditorMouseMoved(start));
    let _ = app.update(Message::EditorMouseMoved(end));
    let _ = app.update(Message::MouseMoved(mouse::Event::CursorMoved {
        position: Point::new(400.0, 500.0),
    }));
    assert_eq!(app.state.read().unwrap().midi_clip_create_end, Some(end));
    let task = app.update(Message::MouseReleased);
    assert!(task.units() > 0, "release must send the AddClip request");
    let bytes = fs::read(root.join("midi/Drums_clip.mid")).expect("created MIDI file");
    midly::Smf::parse(&bytes).expect("valid MIDI file");
    assert!(app.state.read().unwrap().midi_clip_create_start.is_none());
    fs::remove_dir_all(root).unwrap();
}

fn clip_move_echo_app() -> Maolan {
    let app = Maolan::default();
    let mut state = app.state.write().expect("state lock poisoned");
    let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
    for (id, start) in [("a0", 1000usize), ("a1", 2000), ("a2", 3000)] {
        a.audio.clips.push(crate::state::AudioClip {
            id: id.to_string(),
            name: format!("{id}.wav"),
            start,
            length: 500,
            offset: 0,
            ..Default::default()
        });
    }
    state.tracks.push(a);
    state
        .tracks
        .push(crate::state::Track::new("b".to_string(), 0.0, 2, 2, 0, 0));
    drop(state);
    app
}

fn clip_move_echo(
    app: &mut Maolan,
    from_track: &str,
    from_index: usize,
    to_track: &str,
    copy: bool,
) {
    use maolan_engine::message::{ClipMoveFrom, ClipMoveTo};
    let _ = app.update(Message::Response(Ok(Action::ClipMove {
        kind: maolan_engine::kind::Kind::Audio,
        from: ClipMoveFrom {
            track_name: from_track.to_string(),
            clip_index: from_index,
        },
        to: ClipMoveTo {
            track_name: to_track.to_string(),
            sample_offset: 9000,
            input_channel: 0,
        },
        copy,
    })));
}

fn selected_pair(state: &crate::state::StateData) -> Vec<(String, usize)> {
    let mut selected = state
        .selected_clips
        .iter()
        .map(|id| (id.track_idx.clone(), id.clip_idx))
        .collect::<Vec<_>>();
    selected.sort();
    selected
}

#[test]
fn clip_move_echo_shifts_selection_above_removed_index() {
    let mut app = clip_move_echo_app();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        for idx in [0usize, 2] {
            state.selected_clips.insert(crate::state::ClipId {
                track_idx: "a".to_string(),
                clip_idx: idx,
                kind: maolan_engine::kind::Kind::Audio,
            });
        }
    }

    // Move the unselected middle clip to another track.
    clip_move_echo(&mut app, "a", 1, "b", false);

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(state.tracks[0].audio.clips.len(), 2);
    assert_eq!(state.tracks[1].audio.clips.len(), 1);
    assert_eq!(state.tracks[1].audio.clips[0].id, "a1");
    assert_eq!(
        selected_pair(&state),
        vec![("a".to_string(), 0), ("a".to_string(), 1)],
        "selection follows the index shift after the removal"
    );
}

#[test]
fn clip_move_echo_reanchors_moved_selected_clip() {
    let mut app = clip_move_echo_app();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.selected_clips.insert(crate::state::ClipId {
            track_idx: "a".to_string(),
            clip_idx: 1,
            kind: maolan_engine::kind::Kind::Audio,
        });
    }

    // Move the selected clip within its track.
    clip_move_echo(&mut app, "a", 1, "a", false);

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(state.tracks[0].audio.clips.len(), 3);
    assert_eq!(state.tracks[0].audio.clips[2].id, "a1");
    assert_eq!(
        selected_pair(&state),
        vec![("a".to_string(), 2)],
        "the moved clip stays selected at its new index"
    );
}

#[test]
fn clip_move_echo_group_sequence_tracks_each_moved_clip() {
    let mut app = clip_move_echo_app();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        for idx in [1usize, 2] {
            state.selected_clips.insert(crate::state::ClipId {
                track_idx: "a".to_string(),
                clip_idx: idx,
                kind: maolan_engine::kind::Kind::Audio,
            });
        }
    }

    // The group drop moves clips back-to-front (descending index).
    clip_move_echo(&mut app, "a", 2, "a", false);
    clip_move_echo(&mut app, "a", 1, "a", false);

    let state = app.state.read().expect("state lock poisoned");
    let ids = state.tracks[0]
        .audio
        .clips
        .iter()
        .map(|clip| clip.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, vec!["a0", "a2", "a1"]);
    assert_eq!(
        selected_pair(&state),
        vec![("a".to_string(), 1), ("a".to_string(), 2)],
        "both moved clips stay selected after the sequence of echoes"
    );
}

#[test]
fn clip_move_copy_echo_moves_selection_to_new_clips() {
    let mut app = clip_move_echo_app();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        for idx in [0usize, 1] {
            state.selected_clips.insert(crate::state::ClipId {
                track_idx: "a".to_string(),
                clip_idx: idx,
                kind: maolan_engine::kind::Kind::Audio,
            });
        }
    }

    // Ctrl+drag copies both selected clips to another track.
    clip_move_echo(&mut app, "a", 0, "b", true);
    clip_move_echo(&mut app, "a", 1, "b", true);

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(
        state.tracks[0].audio.clips.len(),
        3,
        "sources stay in place"
    );
    assert_eq!(state.tracks[1].audio.clips.len(), 2);
    assert_eq!(
        selected_pair(&state),
        vec![("b".to_string(), 0), ("b".to_string(), 1)],
        "only the newly copied clips remain selected"
    );
}

#[test]
fn piano_scroll_and_zoom_messages_update_state() {
    let mut app = Maolan::default();

    let _ = app.update(Message::PianoZoomXChanged(3.0));
    let _ = app.update(Message::PianoZoomYChanged(2.0));
    let _ = app.update(Message::PianoTimelineZoomByScroll(1.0));
    let _ = app.update(Message::PianoScrollChanged { x: 1.5, y: -1.0 });
    let _ = app.update(Message::PianoScrollXChanged(0.25));
    let _ = app.update(Message::PianoScrollYChanged(0.75));

    let state = app.state.read().expect("state lock poisoned");
    assert!(state.piano_zoom_x > 3.0);
    assert_eq!(state.piano_zoom_y, 2.0);
    assert_eq!(state.piano_scroll_x, 0.25);
    assert_eq!(state.piano_scroll_y, 0.75);
}

#[test]
fn piano_controller_selector_messages_switch_lane_and_sysex_panel() {
    let mut app = Maolan::default();

    let _ = app.update(Message::PianoControllerLaneSelected(
        crate::message::PianoControllerLane::SysEx,
    ));
    {
        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(
            state.piano_controller_lane,
            crate::message::PianoControllerLane::SysEx
        );
        assert!(state.piano_sysex_panel_open);
    }

    let _ = app.update(Message::PianoControllerKindSelected(74));
    let _ = app.update(Message::PianoVelocityKindSelected(
        crate::message::PianoVelocityKind::ReleaseVelocity,
    ));
    let _ = app.update(Message::PianoRpnKindSelected(
        crate::message::PianoRpnKind::FineTuning,
    ));
    let _ = app.update(Message::PianoNrpnKindSelected(
        crate::message::PianoNrpnKind::VibratoDepth,
    ));

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(
        state.piano_controller_lane,
        crate::message::PianoControllerLane::Nrpn
    );
    assert_eq!(state.piano_controller_kind, 74);
    assert_eq!(
        state.piano_velocity_kind,
        crate::message::PianoVelocityKind::ReleaseVelocity
    );
    assert_eq!(
        state.piano_rpn_kind,
        crate::message::PianoRpnKind::FineTuning
    );
    assert_eq!(
        state.piano_nrpn_kind,
        crate::message::PianoNrpnKind::VibratoDepth
    );
    assert!(!state.piano_sysex_panel_open);
}
