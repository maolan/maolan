use super::*;

    #[test]
    fn clip_drop_only_submits_a_move_for_a_changed_destination_or_copy() {
        let track = audio_track("a", &[20_000_001]);
        let drop = |target, offset, lane, copy| {
            Maolan::timeline_clip_move(&track, Kind::Audio, 0, target, offset, lane, copy)
        };
        assert!(drop("a", 0.25, 0, false).is_none());
        assert!(drop("a", 1.0, 0, false).is_some());
        assert!(drop("a", 0.0, 1, false).is_some());
        assert!(drop("b", 0.0, 0, false).is_some());
        assert!(drop("a", 0.0, 0, true).is_some());
    }

    #[test]
    fn group_drag_horizontal_moves_all_selected_tracks() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000]));
        state.tracks.push(audio_track("b", &[2000]));
        state.tracks.push(audio_track("c", &[3000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "c", 0, Kind::Audio);

        let moves = Maolan::selected_group_clip_moves(
            &state,
            Kind::Audio,
            "a",
            0,
            "a",
            480.0,
            0.0,
            0,
            false,
        )
        .expect("multi-track selection is a group drag");

        assert_eq!(moves.len(), 2);
        let mut targets = moves.iter().map(move_target).collect::<Vec<_>>();
        targets.sort();
        assert_eq!(
            targets,
            vec![("a", "a", 1480), ("c", "c", 3480)],
            "each clip moves by the same offset within its own track"
        );
    }

    #[test]
    fn group_drag_shifts_members_by_track_delta() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000]));
        state.tracks.push(audio_track("b", &[2000]));
        state.tracks.push(audio_track("c", &[3000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "c", 0, Kind::Audio);

        // Drop the dragged clip one track down; the member on "c" would land
        // past the last track and must stay in place.
        let moves =
            Maolan::selected_group_clip_moves(&state, Kind::Audio, "a", 0, "b", 0.0, 0.0, 0, false)
                .expect("multi-track selection is a group drag");

        assert_eq!(moves.len(), 1);
        assert_eq!(move_target(&moves[0]), ("a", "b", 1000));
    }

    #[test]
    fn group_drag_skips_incompatible_target_tracks() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000]));
        // "b" has a different audio channel count and cannot accept the clips.
        let mut mismatched = crate::state::Track::new("b".to_string(), 0.0, 1, 1, 0, 0);
        mismatched.audio.clips.push(crate::state::AudioClip {
            name: "b.wav".to_string(),
            start: 2000,
            length: 100,
            offset: 0,
            ..Default::default()
        });
        state.tracks.push(mismatched);
        state.tracks.push(audio_track("c", &[3000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "c", 0, Kind::Audio);

        // Drag down one track: "a" -> "b" is incompatible (skipped), while
        // "c" -> "d" does not exist (out of range, skipped).
        let moves =
            Maolan::selected_group_clip_moves(&state, Kind::Audio, "a", 0, "b", 0.0, 0.0, 0, false)
                .expect("multi-track selection is a group drag");
        assert!(
            moves.is_empty(),
            "no clip has a compatible target, all stay in place"
        );
    }

    #[test]
    fn group_drag_removes_clips_back_to_front_per_track() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000, 5000]));
        state.tracks.push(audio_track("b", &[2000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "a", 1, Kind::Audio);
        select(&mut state, "b", 0, Kind::Audio);

        let moves = Maolan::selected_group_clip_moves(
            &state,
            Kind::Audio,
            "a",
            0,
            "a",
            480.0,
            0.0,
            0,
            false,
        )
        .expect("same-track multi-selection is a group drag");

        // Without copying, each track's clips must move in descending index
        // order so the removals do not shift the later indices.
        let order = moves
            .iter()
            .map(|m| match m {
                Action::ClipMove { from, .. } => (from.track_name.as_str(), from.clip_index),
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(order, vec![("a", 1), ("a", 0), ("b", 0)]);
        assert!(
            moves
                .iter()
                .all(|m| !matches!(m, Action::ClipMove { copy: true, .. }))
        );
    }

    #[test]
    fn group_drag_copy_keeps_ascending_order() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000, 5000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "a", 1, Kind::Audio);

        let moves = Maolan::selected_group_clip_moves(
            &state,
            Kind::Audio,
            "a",
            0,
            "a",
            480.0,
            0.0,
            0,
            true,
        )
        .expect("same-track multi-selection is a group drag");

        let order = moves
            .iter()
            .map(|m| match m {
                Action::ClipMove { from, .. } => from.clip_index,
                _ => unreachable!(),
            })
            .collect::<Vec<_>>();
        assert_eq!(order, vec![0, 1]);
        assert!(
            moves
                .iter()
                .all(|m| matches!(m, Action::ClipMove { copy: true, .. }))
        );
    }

    #[test]
    fn single_selection_and_unselected_drag_are_not_group_drags() {
        let mut state = crate::state::StateData::default();
        state.tracks.push(audio_track("a", &[1000]));
        state.tracks.push(audio_track("b", &[2000]));
        select(&mut state, "a", 0, Kind::Audio);
        select(&mut state, "b", 0, Kind::Audio);

        // Only one selected clip of this kind.
        let mut single = crate::state::StateData::default();
        single.tracks.push(audio_track("a", &[1000]));
        single.tracks.push(audio_track("b", &[2000]));
        select(&mut single, "a", 0, Kind::Audio);
        assert!(
            Maolan::selected_group_clip_moves(
                &single,
                Kind::Audio,
                "a",
                0,
                "b",
                0.0,
                0.0,
                0,
                false
            )
            .is_none()
        );

        // Dragging a clip that is not part of the selection.
        assert!(
            Maolan::selected_group_clip_moves(&state, Kind::Audio, "a", 0, "b", 0.0, 0.0, 0, false)
                .is_some()
        );
        let mut unselected = crate::state::StateData::default();
        unselected.tracks.push(audio_track("a", &[1000]));
        unselected.tracks.push(audio_track("b", &[2000]));
        select(&mut unselected, "b", 0, Kind::Audio);
        assert!(
            Maolan::selected_group_clip_moves(
                &unselected,
                Kind::Audio,
                "a",
                0,
                "b",
                0.0,
                0.0,
                0,
                false
            )
            .is_none(),
            "dragging an unselected clip is not a group drag"
        );
    }

    #[test]
    fn clip_resize_group_requires_multi_selection_of_dragged_clip() {
        // Dragging an unselected clip is a single-clip resize even when
        // other clips are selected.
        let mut unselected = crate::state::StateData::default();
        unselected.tracks.push(audio_track("a", &[1000]));
        unselected.tracks.push(audio_track("b", &[2000, 3000]));
        select(&mut unselected, "b", 0, Kind::Audio);
        select(&mut unselected, "b", 1, Kind::Audio);
        assert!(clip_resize_group(&unselected, Kind::Audio, "a", 0).is_empty());

        // A lone selected clip is a single-clip resize.
        let mut single = crate::state::StateData::default();
        single.tracks.push(audio_track("a", &[1000]));
        single.tracks.push(audio_track("b", &[2000]));
        select(&mut single, "a", 0, Kind::Audio);
        assert!(clip_resize_group(&single, Kind::Audio, "a", 0).is_empty());

        // Multi-selection across tracks resizes together.
        let mut multi = crate::state::StateData::default();
        multi.tracks.push(audio_track("a", &[1000]));
        multi.tracks.push(audio_track("b", &[2000]));
        select(&mut multi, "a", 0, Kind::Audio);
        select(&mut multi, "b", 0, Kind::Audio);
        let mut group = clip_resize_group(&multi, Kind::Audio, "a", 0);
        group.sort_by(|x, y| x.clip.track_idx.cmp(&y.clip.track_idx));
        assert_eq!(group.len(), 2);
        assert_eq!(group[0].clip.track_idx, "a");
        assert_eq!(group[0].initial_start, 1000);
        assert_eq!(group[1].clip.track_idx, "b");
        assert_eq!(group[1].initial_start, 2000);

        // Clips of the other kind and locked clips stay out of the group.
        let mut mixed = crate::state::StateData::default();
        mixed.tracks.push(audio_track("a", &[1000]));
        let mut locked_track = audio_track("b", &[2000]);
        locked_track.audio.clips[0].take_lane_locked = true;
        mixed.tracks.push(locked_track);
        select(&mut mixed, "a", 0, Kind::Audio);
        select(&mut mixed, "b", 0, Kind::Audio);
        let group = clip_resize_group(&mixed, Kind::Audio, "a", 0);
        assert!(
            group.is_empty(),
            "the only other selected clip is locked, so this is a single resize"
        );
    }

    #[test]
    fn group_drag_moves_selected_audio_and_midi_clips_together() {
        let mut state = crate::state::StateData::default();
        let mut track = crate::state::Track::new("combined".to_string(), 0.0, 2, 2, 1, 1);
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio.wav".to_string(),
            start: 1000,
            length: 100,
            ..Default::default()
        });
        track.midi.clips.push(crate::state::MIDIClip {
            name: "midi.mid".to_string(),
            start: 2000,
            length: 100,
            ..Default::default()
        });
        state.tracks.push(track);
        select(&mut state, "combined", 0, Kind::Audio);
        select(&mut state, "combined", 0, Kind::MIDI);

        let moves = Maolan::selected_group_clip_moves(
            &state,
            Kind::Audio,
            "combined",
            0,
            "combined",
            480.0,
            0.0,
            0,
            false,
        )
        .expect("mixed selection is a group drag");

        assert_eq!(moves.len(), 2);
        for kind in [Kind::Audio, Kind::MIDI] {
            let action = moves
                .iter()
                .find(|action| matches!(action, Action::ClipMove { kind: k, .. } if *k == kind))
                .expect("each selected clip type has a move");
            let expected_start = if kind == Kind::Audio { 1480 } else { 2480 };
            assert_eq!(
                move_target(action),
                ("combined", "combined", expected_start)
            );
        }
    }

    #[test]
    fn midi_group_drag_uses_midi_clips() {
        let mut state = crate::state::StateData::default();
        let midi_track = |name: &str, start: usize| {
            let mut track = crate::state::Track::new(name.to_string(), 0.0, 0, 0, 1, 1);
            track.midi.clips.push(crate::state::MIDIClip {
                name: format!("{name}.midi"),
                start,
                length: 100,
                offset: 0,
                ..Default::default()
            });
            track
        };
        state.tracks.push(midi_track("m1", 1000));
        state.tracks.push(midi_track("m2", 2000));
        select(&mut state, "m1", 0, Kind::MIDI);
        select(&mut state, "m2", 0, Kind::MIDI);

        let moves = Maolan::selected_group_clip_moves(
            &state,
            Kind::MIDI,
            "m1",
            0,
            "m1",
            480.0,
            0.0,
            0,
            false,
        )
        .expect("multi-track midi selection is a group drag");

        let mut targets = moves.iter().map(move_target).collect::<Vec<_>>();
        targets.sort();
        assert_eq!(targets, vec![("m1", "m1", 1480), ("m2", "m2", 2480)]);
    }

    #[test]
    fn plugin_graph_refresh_preserves_cached_plugin_state() {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        fn plugin(instance_id: usize, state: Option<serde_json::Value>) -> PluginGraphPlugin {
            PluginGraphPlugin {
                node: PluginGraphNode::ClapPluginInstance(instance_id),
                instance_id,
                format: "CLAP".to_string(),
                uri: "/tmp/maolan_plugins.clap".to_string(),
                plugin_id: "rs.maolan.kick".to_string(),
                name: "Maolan Kick".to_string(),
                main_audio_inputs: 0,
                main_audio_outputs: 2,
                audio_inputs: 0,
                audio_outputs: 2,
                midi_inputs: 1,
                midi_outputs: 0,
                state,
                bypassed: false,
            }
        }

        let mut state = crate::state::StateData::default();
        state.plugin_graphs_by_track.insert(
            "Kick".to_string(),
            (vec![plugin(7, Some(json!({"bytes": [1, 2, 3]})))], vec![]),
        );
        let mut refreshed = vec![plugin(7, None)];

        Maolan::preserve_plugin_graph_states_from_cache("Kick", &state, &mut refreshed);

        assert_eq!(refreshed[0].state, Some(json!({"bytes": [1, 2, 3]})));
    }

    #[test]
    fn active_workspace_cursor_prefers_editor_cursor() {
        let app = Maolan {
            state: {
                let state = crate::state::State::default();
                {
                    let mut guard = state.write().expect("state lock poisoned");
                    guard.cursor = Point::new(10.0, 20.0);
                    guard.editor_cursor = Some(Point::new(30.0, 40.0));
                }
                state
            },
            ..Maolan::default()
        };

        assert_eq!(app.active_workspace_cursor(), Point::new(30.0, 40.0));
    }

    #[test]
    fn active_workspace_cursor_falls_back_to_global_cursor() {
        let app = Maolan {
            state: {
                let state = crate::state::State::default();
                state.write().expect("state lock poisoned").cursor = Point::new(10.0, 20.0);
                state
            },
            ..Maolan::default()
        };

        assert_eq!(app.active_workspace_cursor(), Point::new(10.0, 20.0));
    }

    #[test]
    fn nearest_clip_edge_sample_prefers_candidate_within_threshold() {
        let (snapped, target, targets) = Maolan::nearest_clip_edge_sample(
            98.0,
            96.0,
            4.0,
            [("a", 70usize), ("b", 100usize), ("c", 130usize)]
                .into_iter()
                .map(|(name, edge)| {
                    (
                        crate::state::ClipId {
                            track_idx: name.to_string(),
                            clip_idx: 0,
                            kind: Kind::Audio,
                        },
                        edge,
                    )
                }),
        );
        assert_eq!(snapped, 100.0);
        assert_eq!(target.unwrap().track_idx, "b");
        assert_eq!(targets.len(), 1);
    }

    #[test]
    fn nearest_clip_edge_sample_falls_back_to_grid_when_no_edge_is_close() {
        let (snapped, target, targets) = Maolan::nearest_clip_edge_sample(
            98.0,
            96.0,
            1.0,
            [("a", 70usize), ("b", 100usize), ("c", 130usize)]
                .into_iter()
                .map(|(name, edge)| {
                    (
                        crate::state::ClipId {
                            track_idx: name.to_string(),
                            clip_idx: 0,
                            kind: Kind::Audio,
                        },
                        edge,
                    )
                }),
        );
        assert_eq!(snapped, 96.0);
        assert!(target.is_none());
        assert!(targets.is_empty());
    }

    #[test]
    fn snapped_clip_move_start_can_snap_using_right_edge() {
        let (snapped, target, targets) = Maolan::snapped_clip_move_start(
            70.0,
            20.0,
            64.0,
            2.0,
            std::iter::once((
                crate::state::ClipId {
                    track_idx: "target".to_string(),
                    clip_idx: 0,
                    kind: Kind::Audio,
                },
                90usize,
            )),
        );
        assert_eq!(snapped, 70.0);
        assert_eq!(target.unwrap().track_idx, "target");
        assert_eq!(targets.len(), 1);
    }

    #[test]
    fn snapped_clip_move_start_uses_clip_edge_over_grid_when_close() {
        let (snapped, target, targets) = Maolan::snapped_clip_move_start(
            91.0,
            12.0,
            96.0,
            2.0,
            [("left", 90usize), ("right", 140usize)]
                .into_iter()
                .map(|(name, edge)| {
                    (
                        crate::state::ClipId {
                            track_idx: name.to_string(),
                            clip_idx: 0,
                            kind: Kind::Audio,
                        },
                        edge,
                    )
                }),
        );
        assert_eq!(snapped, 90.0);
        assert_eq!(target.unwrap().track_idx, "left");
        assert_eq!(targets.len(), 1);
    }

    #[test]
    fn snapped_clip_move_start_does_not_snap_right_when_dragging_past_session_start() {
        let raw_start = -8.0;
        let snapped_start = 0.0;
        let (resolved_start, _target, _targets) = Maolan::snapped_clip_move_start(
            raw_start,
            100.0,
            snapped_start,
            20.0,
            std::iter::once((
                crate::state::ClipId {
                    track_idx: "other".to_string(),
                    clip_idx: 0,
                    kind: Kind::Audio,
                },
                105usize,
            )),
        );

        assert!(resolved_start > 0.0);
        let clamped_start = if raw_start < 0.0 {
            resolved_start.min(snapped_start)
        } else {
            resolved_start
        };
        assert_eq!(clamped_start, 0.0);
    }

    #[test]
    fn generate_audio_progress_message_uses_normalized_scale() {
        let mut app = Maolan {
            generate: GenerateState {
                generate_audio_in_progress: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::GenerateAudioProgress {
            progress: 0.42,
            operation: Some("Generating".to_string()),
        });

        assert!((app.generate.generate_audio_progress - 0.42).abs() < f32::EPSILON);
        assert_eq!(
            app.generate.generate_audio_operation.as_deref(),
            Some("Generating")
        );
    }

    #[test]
    fn modulator_target_confirm_adds_volume_target() {
        let mut app = Maolan {
            modulators: vec![crate::state::Modulator::new(1)],
            ..Maolan::default()
        };
        app.modulator_target_dialog
            .open(crate::state::ModulatorTargetDialog {
                modulator_id: 1,
                track_name: "Drums".to_string(),
                target: crate::message::TrackAutomationTarget::Volume,
                min_input: "-90".to_string(),
                max_input: "20".to_string(),
                existing: false,
            });

        let _ = app.update(Message::ModulatorTargetConfirm);

        let m = app.modulators.iter().find(|m| m.id == 1).unwrap();
        assert_eq!(m.targets.len(), 1);
        assert_eq!(m.targets[0].track_name, "Drums");
        assert_eq!(
            m.targets[0].target,
            crate::message::TrackAutomationTarget::Volume
        );
        assert!((m.targets[0].min - -90.0).abs() < f32::EPSILON);
        assert!((m.targets[0].max - 20.0).abs() < f32::EPSILON);
        assert!(!app.modulator_target_dialog.is_open());
    }
