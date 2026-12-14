use super::*;

    fn app_with_drum_notes(notes: Vec<crate::state::PianoNote>) -> Maolan {
        let state = crate::state::State::default();
        {
            let mut guard = state.write().expect("state lock poisoned");
            guard.view = crate::state::View::Piano;
            guard.piano = Some(crate::state::PianoData {
                track_idx: "Drums".to_string(),
                clip_index: 0,
                clip_start_samples: 0,
                clip_length_samples: 1000,
                notes,
                controllers: Vec::new(),
                sysexes: Vec::new(),
                midnam_note_names: std::collections::HashMap::new(),
            });
            guard.piano_selected_notes = std::collections::HashSet::new();
        }
        Maolan {
            state,
            ..Maolan::default()
        }
    }

    #[test]
    fn changing_midi_editor_mode_marks_session_unsaved() {
        let state = crate::state::State::default();
        {
            let mut guard = state.write().expect("state lock poisoned");
            guard.view = crate::state::View::Piano;
            guard.piano = Some(crate::state::PianoData {
                track_idx: "Drums".to_string(),
                clip_index: 0,
                clip_start_samples: 0,
                clip_length_samples: 1000,
                notes: Vec::new(),
                controllers: Vec::new(),
                sysexes: Vec::new(),
                midnam_note_names: std::collections::HashMap::new(),
            });
            guard.tracks.push(crate::state::Track::new(
                "Drums".to_string(),
                0.0,
                0,
                2,
                1,
                0,
            ));
        }
        let mut app = Maolan {
            state,
            ..Maolan::default()
        };

        let _ = app.update(Message::MidiEditorViewModeSelected(
            crate::message::MidiEditorViewMode::DrumGrid,
        ));

        assert!(app.session_ops.has_unsaved_changes);
        assert_eq!(
            app.state.read().unwrap().tracks[0].midi.editor_view_mode,
            crate::message::MidiEditorViewMode::DrumGrid
        );
    }

    #[test]
    fn piano_fit_clip_zoom_x_fits_clip_to_midi_viewport() {
        let app = Maolan {
            size: maolan_widgets::iced::Size::new(1200.0, 800.0),
            ui: UiState {
                zoom_visible_bars: 127.0,
                ..Default::default()
            },
            ..Maolan::default()
        };
        let clip_length_samples = 960_000;
        let zoom_x = app.piano_fit_clip_zoom_x(clip_length_samples);
        let rendered_width = clip_length_samples as f32 * app.pixels_per_sample() * zoom_x;

        assert!(zoom_x >= H_ZOOM_MIN);
        assert!(zoom_x <= H_ZOOM_MAX);
        assert!(rendered_width <= app.piano_timeline_viewport_width() + 0.5);
    }

    #[test]
    fn select_all_in_piano_view_selects_all_edited_clip_notes() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 36,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 38,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 300,
                length_samples: 10,
                pitch: 42,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [1].iter().copied().collect();

        let _ = app.update(Message::SelectAll);

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.piano_selected_notes.len(), 3);
        assert!(state.piano_selected_notes.contains(&0));
        assert!(state.piano_selected_notes.contains(&1));
        assert!(state.piano_selected_notes.contains(&2));
    }

    #[test]
    fn midi_insert_response_sorts_open_editor_notes_like_engine() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 64,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 400,
                length_samples: 10,
                pitch: 67,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);

        let _ = app.update(Message::Response(Ok(
            maolan_engine::message::Action::InsertMidiNotes {
                track_name: "Drums".to_string(),
                clip_index: 0,
                notes: vec![(
                    2,
                    maolan_engine::message::MidiNoteData {
                        start_sample: 100,
                        length_samples: 10,
                        pitch: 60,
                        velocity: 100,
                        channel: 0,
                        mpe: Default::default(),
                    },
                )],
            },
        )));

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        let starts = piano
            .notes
            .iter()
            .map(|note| note.start_sample)
            .collect::<Vec<_>>();
        assert_eq!(starts, vec![100, 200, 400]);
    }

    #[test]
    fn midi_modify_response_remaps_selection_after_sorting_open_editor_notes() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 60,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 64,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [1].iter().copied().collect();

        let moved_note = maolan_engine::message::MidiNoteData {
            start_sample: 50,
            length_samples: 10,
            pitch: 64,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let _ = app.update(Message::Response(Ok(
            maolan_engine::message::Action::ModifyMidiNotes {
                track_name: "Drums".to_string(),
                clip_index: 0,
                note_indices: vec![1],
                new_notes: vec![moved_note],
                old_notes: Vec::new(),
            },
        )));

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        let starts = piano
            .notes
            .iter()
            .map(|note| note.start_sample)
            .collect::<Vec<_>>();
        assert_eq!(starts, vec![50, 100]);
        assert_eq!(state.piano_selected_notes.len(), 1);
        assert!(state.piano_selected_notes.contains(&0));
    }

    #[test]
    fn drum_click_on_selected_note_preserves_multi_selection() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 36,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 38,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [0, 1].iter().copied().collect();

        let _ = app.update(Message::DrumNoteSelected(0));

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.piano_selected_notes.len(), 2);
        assert!(state.piano_selected_notes.contains(&0));
        assert!(state.piano_selected_notes.contains(&1));
    }

    #[test]
    fn drum_note_move_moves_all_selected_notes() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 36,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 38,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [0, 1].iter().copied().collect();
        app.timing.midi_snap_mode = crate::message::SnapMode::NoSnap;

        let _ = app.update(Message::DrumNoteMove {
            note_index: 0,
            delta_samples: 50,
            target_pitch: 36,
        });

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        assert_eq!(piano.notes[0].start_sample, 150);
        assert_eq!(piano.notes[1].start_sample, 250);
        assert_eq!(piano.notes[0].pitch, 36);
        assert_eq!(piano.notes[1].pitch, 38);
    }

    #[test]
    fn drum_note_move_right_near_snap_step_moves_to_next_step() {
        let mut app = app_with_drum_notes(vec![crate::state::PianoNote {
            start_sample: 24_000,
            length_samples: 10,
            pitch: 38,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        }]);
        app.timing.midi_snap_mode = crate::message::SnapMode::Beat;

        let _ = app.update(Message::DrumNoteMove {
            note_index: 0,
            delta_samples: 23_900,
            target_pitch: 38,
        });

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        assert_eq!(piano.notes[0].start_sample, 48_000);
    }

    #[test]
    fn drum_note_move_can_move_selected_notes_between_rows() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 36,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 38,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [0, 1].iter().copied().collect();
        app.timing.midi_snap_mode = crate::message::SnapMode::NoSnap;

        let _ = app.update(Message::DrumNoteMove {
            note_index: 0,
            delta_samples: 0,
            target_pitch: 37,
        });

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        assert_eq!(piano.notes[0].pitch, 37);
        assert_eq!(piano.notes[1].pitch, 39);
    }

    #[test]
    fn ctrl_drum_note_move_leaves_original_notes_in_place() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 36,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 38,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.piano_selected_notes = [0, 1].iter().copied().collect();
            state.ctrl = !cfg!(target_os = "macos");
            state.alt = cfg!(target_os = "macos");
        }
        app.timing.midi_snap_mode = crate::message::SnapMode::NoSnap;

        let _ = app.update(Message::DrumNoteMove {
            note_index: 0,
            delta_samples: 50,
            target_pitch: 37,
        });

        let state = app.state.read().expect("state lock poisoned");
        let piano = state.piano.as_ref().unwrap();
        assert_eq!(piano.notes.len(), 2);
        assert_eq!(piano.notes[0].start_sample, 100);
        assert_eq!(piano.notes[0].pitch, 36);
        assert_eq!(piano.notes[1].start_sample, 200);
        assert_eq!(piano.notes[1].pitch, 38);
        assert!(state.piano_selected_notes.is_empty());
    }

    #[test]
    fn midi_clock_and_timecode_follow_preferences_can_be_combined() {
        let mut app = Maolan::default();

        let _ = app.update(Message::PreferencesMidiTimecodeModeSelected(Some(false)));
        let _ = app.update(Message::PreferencesMidiClockModeSelected(Some(false)));

        assert_eq!(app.prefs_midi_timecode_master, Some(false));
        assert_eq!(app.prefs_midi_clock_master, Some(false));
    }

    #[test]
    fn piano_note_click_and_edge_click_do_not_submit_edits() {
        let mut app = app_with_drum_notes(vec![crate::state::PianoNote {
            start_sample: 100,
            length_samples: 10,
            pitch: 60,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        }]);
        let position = Point::new(10.0, 20.0);
        let _ = app.handle_piano_message(Message::PianoNoteClick {
            note_index: 0,
            position,
        });
        assert_eq!(
            app.handle_piano_message(Message::PianoNotesEndDrag).units(),
            1
        );

        for resize_start in [true, false] {
            let _ = app.handle_piano_message(Message::PianoNoteResizeStart {
                note_index: 0,
                position,
                resize_start,
            });
            assert_eq!(
                app.handle_piano_message(Message::PianoNoteResizeEnd)
                    .units(),
                0
            );
        }
    }

    #[test]
    fn piano_click_on_selected_note_preserves_multi_selection() {
        let mut app = app_with_drum_notes(vec![
            crate::state::PianoNote {
                start_sample: 100,
                length_samples: 10,
                pitch: 60,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
            crate::state::PianoNote {
                start_sample: 200,
                length_samples: 10,
                pitch: 64,
                velocity: 100,
                channel: 0,
                mpe: Default::default(),
            },
        ]);
        app.state
            .write()
            .expect("state lock poisoned")
            .piano_selected_notes = [0, 1].iter().copied().collect();

        let _ = app.update(Message::PianoNoteClick {
            note_index: 0,
            position: Point::new(10.0, 20.0),
        });

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.piano_selected_notes.len(), 2);
        let dragging = state.piano_dragging_notes.as_ref().unwrap();
        assert_eq!(dragging.note_indices.len(), 2);
        assert!(dragging.note_indices.contains(&0));
        assert!(dragging.note_indices.contains(&1));
    }

    #[test]
    fn drag_audition_switches_notes_and_stops_in_both_editors() {
        fn pitches(app: &Maolan) -> Vec<u8> {
            let state = app.state.read().expect("state lock poisoned");
            state
                .piano_audition_notes
                .iter()
                .map(|(_, note)| *note)
                .collect()
        }

        fn highlight(app: &Maolan) -> (bool, Option<usize>) {
            let state = app.state.read().expect("state lock poisoned");
            (
                state.piano_drag_highlight_active,
                state.piano_drag_hovered_note,
            )
        }

        let notes = || {
            vec![
                crate::state::PianoNote {
                    start_sample: 100,
                    length_samples: 10,
                    pitch: 60,
                    velocity: 100,
                    channel: 0,
                    mpe: Default::default(),
                },
                crate::state::PianoNote {
                    start_sample: 200,
                    length_samples: 10,
                    pitch: 64,
                    velocity: 100,
                    channel: 0,
                    mpe: Default::default(),
                },
            ]
        };
        let position = Point::new(10.0, 20.0);

        let mut piano = app_with_drum_notes(notes());
        let _ = piano.handle_piano_message(Message::PianoNoteClick {
            note_index: 0,
            position,
        });
        assert_eq!(pitches(&piano), [60]);
        assert_eq!(highlight(&piano), (true, Some(0)));
        let _ = piano.handle_piano_message(Message::PianoNotesDrag {
            position,
            note_index: Some(1),
        });
        assert_eq!(pitches(&piano), [64]);
        assert_eq!(highlight(&piano), (true, Some(1)));
        let _ = piano.handle_piano_message(Message::PianoNotesDrag {
            position,
            note_index: None,
        });
        assert!(pitches(&piano).is_empty());
        assert_eq!(highlight(&piano), (true, None));
        let _ = piano.handle_piano_message(Message::PianoNotesDrag {
            position,
            note_index: Some(1),
        });
        assert_eq!(pitches(&piano), [64]);
        let _ = piano.handle_piano_message(Message::PianoNotesEndDrag);
        assert!(pitches(&piano).is_empty());
        assert_eq!(highlight(&piano), (false, None));

        let mut drum = app_with_drum_notes(notes());
        let _ = drum.handle_piano_message(Message::DrumNoteSelected(0));
        assert_eq!(pitches(&drum), [60]);
        assert_eq!(highlight(&drum), (true, Some(0)));
        let _ = drum.handle_piano_message(Message::DrumNoteDragHover {
            note_index: Some(1),
        });
        assert_eq!(pitches(&drum), [64]);
        assert_eq!(highlight(&drum), (true, Some(1)));
        let _ = drum.handle_piano_message(Message::DrumNoteDragHover { note_index: None });
        assert!(pitches(&drum).is_empty());
        assert_eq!(highlight(&drum), (true, None));
        let _ = drum.handle_piano_message(Message::DrumNoteDragHover {
            note_index: Some(1),
        });
        assert_eq!(pitches(&drum), [64]);
        let _ = drum.handle_piano_message(Message::DrumNoteDragEnd);
        assert!(pitches(&drum).is_empty());
        assert_eq!(highlight(&drum), (false, None));
    }
