use super::*;
use crate::state::StateData;

const MIXER_STRIP_SPACING: f32 = 2.0;
const MIXER_ROW_PADDING_X: f32 = 8.0;
const MIXER_OVERSCAN_PX: f32 = 160.0;

fn mixer_strip_width_for_channels(channels: usize) -> f32 {
    use crate::consts::workspace_mixer::{
        BAY_INSET, FADER_WIDTH, METER_BAR_GAP, METER_BAR_WIDTH, METER_PAD_X, SCALE_WIDTH,
        STRIP_WIDTH,
    };

    let channels = channels.max(1);
    let meter_inner_width =
        channels as f32 * METER_BAR_WIDTH + (channels.saturating_sub(1) as f32 * METER_BAR_GAP);
    let meter_total_width = meter_inner_width + (METER_PAD_X * 2.0);
    (FADER_WIDTH + SCALE_WIDTH + 3.0 + 8.0 + meter_total_width + 16.0 + (BAY_INSET * 2.0))
        .max(STRIP_WIDTH)
}

fn visible_mixer_track_names(
    app: &Maolan,
    state: &StateData,
) -> Option<std::collections::HashSet<String>> {
    if !app.ui.mixer_visible {
        return None;
    }

    let metronome_width = if state.metronome_enabled {
        state
            .tracks
            .iter()
            .find(|track| track.name == crate::consts::state_ids::METRONOME_TRACK_ID)
            .map(|track| mixer_strip_width_for_channels(track.audio.outs))
            .unwrap_or(0.0)
    } else {
        0.0
    };
    let hw_out_channels = state.hw_out.as_ref().map(|hw| hw.channels).unwrap_or(0);
    let master_width = mixer_strip_width_for_channels(hw_out_channels.max(1));
    let output_width = master_width
        + metronome_width
        + if metronome_width > 0.0 {
            MIXER_STRIP_SPACING
        } else {
            0.0
        };
    let viewport_width = (app.size.width - output_width).max(0.0);

    let tracks: Vec<_> = state
        .tracks
        .iter()
        .filter(|track| track.name != crate::consts::state_ids::METRONOME_TRACK_ID)
        .collect();
    if tracks.is_empty() {
        return Some(std::collections::HashSet::new());
    }

    let content_width = tracks
        .iter()
        .map(|track| mixer_strip_width_for_channels(track.audio.outs))
        .sum::<f32>()
        + (MIXER_STRIP_SPACING * tracks.len().saturating_sub(1) as f32)
        + (MIXER_ROW_PADDING_X * 2.0);
    if viewport_width <= 0.0 || content_width <= viewport_width {
        return Some(tracks.into_iter().map(|track| track.name.clone()).collect());
    }

    let max_scroll = (content_width - viewport_width).max(0.0);
    let left_edge =
        (app.ui.mixer_scroll_x.clamp(0.0, 1.0) * max_scroll - MIXER_OVERSCAN_PX).max(0.0);
    let right_edge = (left_edge + viewport_width + (MIXER_OVERSCAN_PX * 2.0)).min(content_width);
    let mut current_x = MIXER_ROW_PADDING_X;
    let mut visible = std::collections::HashSet::new();
    for track in tracks {
        let width = mixer_strip_width_for_channels(track.audio.outs);
        let strip_start = current_x;
        let strip_end = strip_start + width;
        if strip_end >= left_edge && strip_start <= right_edge {
            visible.insert(track.name.clone());
        }
        current_x = strip_end + MIXER_STRIP_SPACING;
    }
    Some(visible)
}

impl Maolan {
    pub(super) fn handle_response_freeze_meter_action(
        &mut self,
        action: &Action,
    ) -> Option<Task<Message>> {
        match action {
            Action::TrackOfflineBounce {
                track_name,
                output_path,
                ..
            } => {
                if self.transfer.export_in_progress
                    && self.transfer.export_pending_bounces.remove(track_name)
                    && self.transfer.export_pending_bounces.is_empty()
                {
                    if let Some(notify) = self.transfer.export_bounce_notify.take() {
                        notify.notify_one();
                    }
                    return Some(Task::none());
                }
                self.pending.freeze_in_progress = false;
                self.pending.freeze_track_name = None;
                if let Some(pending) = self.pending.pending_track_freeze_bounce.remove(track_name) {
                    if self.pending.freeze_cancel_requested {
                        self.pending.freeze_cancel_requested = false;
                        if let Err(_err) = std::fs::remove_file(output_path) {}
                        self.state.write().expect("state lock poisoned").message =
                            format!("Freeze canceled for '{}'", track_name);
                        return Some(Task::none());
                    }
                    {
                        let mut state = self.state.write().expect("state lock poisoned");
                        if let Some(track_mut) =
                            state.tracks.iter_mut().find(|t| t.name == *track_name)
                        {
                            track_mut.frozen_audio_backup = pending.backup_audio.clone();
                            track_mut.frozen_midi_backup = pending.backup_midi.clone();
                            track_mut.frozen_render_clip = Some(pending.rendered_clip_rel.clone());
                            state.message = format!("Frozen track '{}'", track_name);
                        }
                    }
                    let mut tasks = vec![self.send(Action::BeginHistoryGroup)];
                    if !pending.backup_audio.is_empty() {
                        tasks.push(self.send(Action::RemoveClip {
                            track_name: track_name.clone(),
                            kind: Kind::Audio,
                            clip_indices: (0..pending.backup_audio.len()).collect(),
                        }));
                    }
                    if !pending.backup_midi.is_empty() {
                        tasks.push(self.send(Action::RemoveClip {
                            track_name: track_name.clone(),
                            kind: Kind::MIDI,
                            clip_indices: (0..pending.backup_midi.len()).collect(),
                        }));
                    }
                    tasks.push(self.send(Action::AddClip {
                        clip_id: crate::state::generate_clip_id(),
                        name: pending.rendered_clip_rel,
                        track_name: track_name.clone(),
                        start: 0,
                        length: pending.rendered_length.max(1),
                        offset: 0,
                        input_channel: 0,
                        muted: false,
                        reversed: false,
                        groove: None,
                        gain_db: 0.0,
                        peaks_file: None,
                        kind: Kind::Audio,
                        fade_enabled: true,
                        fade_in_samples: DEFAULT_FADE_SAMPLES,
                        fade_out_samples: DEFAULT_FADE_SAMPLES,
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
                    }));
                    tasks.push(self.send(Action::TrackSetFrozen {
                        track_name: track_name.clone(),
                        frozen: true,
                    }));
                    tasks.push(self.send(Action::EndHistoryGroup));
                    return Some(Task::batch(tasks));
                }
                Some(Task::none())
            }
            Action::TrackOfflineBounceProgress {
                track_name,
                progress,
                operation,
            } => {
                if self.transfer.export_in_progress
                    && self.transfer.export_pending_bounces.contains(track_name)
                {
                    self.transfer.export_progress = 0.05 + progress * 0.15;
                    self.transfer.export_operation = operation
                        .clone()
                        .or_else(|| Some("Bouncing tracks...".to_string()));
                    return Some(Task::none());
                }
                self.pending.freeze_in_progress = true;
                self.pending.freeze_track_name = Some(track_name.clone());
                self.pending.freeze_progress = *progress;
                let percent = (progress * 100.0).round().clamp(0.0, 100.0) as u32;
                self.state.write().expect("state lock poisoned").message =
                    if self.pending.freeze_cancel_requested {
                        format!("Canceling freeze ({percent}%)...")
                    } else if let Some(op) = operation {
                        format!("{} ({percent}%)", op)
                    } else {
                        format!("Rendering freeze ({percent}%)")
                    };
                Some(Task::none())
            }
            Action::TrackOfflineBounceCanceled { track_name } => {
                self.pending.freeze_in_progress = false;
                self.pending.freeze_track_name = None;
                self.pending.freeze_progress = 0.0;
                self.pending.freeze_cancel_requested = false;
                self.pending.pending_track_freeze_bounce.remove(track_name);
                self.state.write().expect("state lock poisoned").message =
                    format!("Freeze canceled for '{}'", track_name);
                Some(Task::none())
            }
            Action::StemsOfflineBounceProgress {
                progress,
                operation,
            } => {
                if self.transfer.export_in_progress
                    && self
                        .transfer
                        .export_pending_bounces
                        .contains(maolan_engine::message::STEMS_BOUNCE_JOB_KEY)
                {
                    self.transfer.export_progress = 0.05 + progress * 0.15;
                    self.transfer.export_operation = operation
                        .clone()
                        .or_else(|| Some("Bouncing tracks...".to_string()));
                    self.update_export_playhead(*progress);
                }
                Some(Task::none())
            }
            Action::StemsOfflineBounced { stems } => {
                if self.transfer.export_in_progress {
                    *self
                        .transfer
                        .export_stem_bounce_outcome
                        .lock()
                        .expect("stem bounce outcome lock poisoned") =
                        crate::gui::field_groups::StemBounceOutcome::Done(stems.clone());
                    if self
                        .transfer
                        .export_pending_bounces
                        .remove(maolan_engine::message::STEMS_BOUNCE_JOB_KEY)
                        && self.transfer.export_pending_bounces.is_empty()
                        && let Some(notify) = self.transfer.export_bounce_notify.take()
                    {
                        notify.notify_one();
                    }
                }
                Some(Task::none())
            }
            Action::StemsOfflineBounceCanceled => {
                if self.transfer.export_in_progress {
                    *self
                        .transfer
                        .export_stem_bounce_outcome
                        .lock()
                        .expect("stem bounce outcome lock poisoned") =
                        crate::gui::field_groups::StemBounceOutcome::Canceled;
                    if self
                        .transfer
                        .export_pending_bounces
                        .remove(maolan_engine::message::STEMS_BOUNCE_JOB_KEY)
                        && self.transfer.export_pending_bounces.is_empty()
                        && let Some(notify) = self.transfer.export_bounce_notify.take()
                    {
                        notify.notify_one();
                    }
                }
                Some(Task::none())
            }
            _ => None,
        }
    }

    /// Apply a meter snapshot to the visible mixer state (smoothing
    /// included). Shared by engine `QueryReply::MeterSnapshot` answers and
    /// the local meter poll, which reads the triple-buffer consumer.
    pub(crate) fn apply_meter_snapshot(
        &mut self,
        hw_out_db: &[f32],
        track_meters: &[(String, Vec<f32>)],
    ) -> Task<Message> {
        let mut state = self.state.write().expect("state lock poisoned");
        let visible_tracks = visible_mixer_track_names(self, &state);
        if hw_out_db.is_empty() && !state.hw_out_meter_db.is_empty() {
            let silence = vec![-90.0; state.hw_out_meter_db.len()];
            Self::smooth_meter_db_levels(&mut state.hw_out_meter_db, &silence);
        } else {
            Self::smooth_meter_db_levels(&mut state.hw_out_meter_db, hw_out_db);
        }
        let muted: Vec<bool> = state
            .tracks
            .iter()
            .map(|track| track.effective_muted(&state.tracks))
            .collect();
        for (track, muted) in state.tracks.iter_mut().zip(muted) {
            // Clear inherited mutes even outside the mixer viewport: these
            // same meter values are also displayed in the timeline.
            if muted {
                track.meter_out_db.fill(-90.0);
                continue;
            }
            if let Some(visible_tracks) = visible_tracks.as_ref()
                && track.name != crate::consts::state_ids::METRONOME_TRACK_ID
                && !visible_tracks.contains(track.name.as_str())
            {
                continue;
            }
            if track_meters.is_empty() {
                let silence = vec![-90.0; track.meter_out_db.len()];
                Self::smooth_meter_db_levels(&mut track.meter_out_db, &silence);
            } else if let Some((_, output_db)) = track_meters
                .iter()
                .find(|(track_name, _)| track_name.as_str() == track.name.as_str())
            {
                Self::smooth_meter_db_levels(&mut track.meter_out_db, output_db);
            } else if !track.meter_out_db.is_empty() {
                let silence = vec![-90.0; track.meter_out_db.len()];
                Self::smooth_meter_db_levels(&mut track.meter_out_db, &silence);
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export_playhead_app() -> Maolan {
        let mut app = Maolan::default();
        app.transfer.export_in_progress = true;
        app.transfer
            .export_pending_bounces
            .insert(maolan_engine::message::STEMS_BOUNCE_JOB_KEY.to_string());
        app.transfer.export_playhead_range = Some((10_000, 110_000));
        app.transfer.export_render_mode = crate::message::ExportRenderMode::StemsPostFader;
        app.transport.playback_rate_hz = 48_000.0;
        app
    }

    #[test]
    fn stems_progress_snaps_playhead_to_export_position() {
        let mut app = export_playhead_app();
        let _ = app.update(Message::Response(Ok(Action::StemsOfflineBounceProgress {
            progress: 0.5,
            operation: Some("Rendering stems".to_string()),
        })));
        assert_eq!(app.transport.transport_samples, 60_000.0);
    }

    #[test]
    fn export_playhead_waits_for_render_progress_and_ignores_transport_reports() {
        let mut app = export_playhead_app();
        app.transport.playing = true;
        app.transport.paused = true;
        app.update_export_playhead(0.5);
        app.handle_response_timing_state_action(&Action::TransportPosition(123));
        app.handle_response_timing_state_action(&Action::TransportPositionAt {
            sample: 456,
            after_frames: 64,
        });
        let _ = app.handle_transport_message(crate::message::Message::PlaybackTick);
        assert_eq!(app.transport.transport_samples, 60_000.0);
        assert!(!app.transport.playing);
        app.update_export_playhead(0.75);
        assert_eq!(app.transport.transport_samples, 85_000.0);
    }

    #[test]
    fn export_playhead_restored_on_completion_error_or_cancellation() {
        for (progress, operation) in [
            (1.0, "Complete"),
            (0.0, "Error: disk full"),
            (0.0, "Error: Export cancelled"),
        ] {
            let mut app = export_playhead_app();
            app.transfer.export_resume_sample = Some(42_000.0);
            app.update_export_playhead(0.5);
            let _ = app.handle_export_message(Message::ExportProgress {
                progress,
                operation: Some(operation.to_string()),
            });
            assert_eq!(app.transport.transport_samples, 42_000.0);
            assert!(!app.export_playhead_active());
            assert!(!app.transfer.export_in_progress);
            app.handle_response_freeze_meter_action(&Action::StemsOfflineBounceProgress {
                progress: 0.9,
                operation: None,
            });
            assert_eq!(app.transport.transport_samples, 42_000.0);
        }
    }

    #[test]
    fn export_blocks_user_actions_until_progress_finishes() {
        let mut app = export_playhead_app();
        let mixer_visible = app.ui.mixer_visible;
        let _ = app.update(Message::ToggleMixerVisibility);
        assert_eq!(app.ui.mixer_visible, mixer_visible);

        let _ = app.update(Message::ExportProgress {
            progress: 1.0,
            operation: Some("Complete".to_string()),
        });
        assert!(!app.transfer.export_in_progress);

        let _ = app.update(Message::ToggleMixerVisibility);
        assert_ne!(app.ui.mixer_visible, mixer_visible);
    }

    #[test]
    fn finishing_export_restores_transport_position() {
        let mut app = export_playhead_app();
        app.transport.transport_samples = 42_000.0;
        app.transfer.export_resume_sample = Some(42_000.0);
        app.update_export_playhead(0.5);
        app.finish_export_playhead();
        assert_eq!(app.transport.transport_samples, 42_000.0);
        assert!(app.transfer.export_playhead_range.is_none());
        assert!(app.transfer.export_resume_sample.is_none());
    }

    #[test]
    fn folder_mute_clears_nested_audio_meters_and_rejects_stale_reports() {
        let mut app = Maolan::default();
        let hierarchy = [
            ("Guitars", None, true),
            ("Guitar 1", Some("Guitars"), true),
            ("G1L1", Some("Guitar 1"), false),
            ("Direct", Some("Guitars"), false),
            ("Nested", Some("Guitar 1"), true),
            ("Deep", Some("Nested"), false),
            ("Unrelated", None, false),
        ];
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tracks = hierarchy
                .iter()
                .map(|(name, parent, folder)| {
                    let mut track = crate::state::Track::new((*name).into(), 0.0, 0, 2, 0, 0);
                    track.parent_track = parent.map(str::to_owned);
                    track.is_folder = *folder;
                    track.meter_out_db = vec![-6.0; 2];
                    track
                })
                .collect();
        }
        assert!(app.handle_response_track_action(&Action::TrackToggleMute("Guitars".into())));
        let assert_silent_descendants = |app: &Maolan| {
            let state = app.state.read().expect("state lock poisoned");
            for track in &state.tracks {
                let expected = if track.name == "Unrelated" {
                    -6.0
                } else {
                    -90.0
                };
                assert_eq!(track.meter_out_db, vec![expected; 2], "{}", track.name);
                assert_eq!(track.muted, track.name == "Guitars");
            }
        };
        assert_silent_descendants(&app);

        let stale_meters: Vec<_> = hierarchy
            .iter()
            .map(|(name, _, _)| ((*name).to_owned(), vec![-6.0; 2]))
            .collect();
        let _ = app.apply_meter_snapshot(&[], &stale_meters);
        for (track_name, output_db) in &stale_meters {
            let _ = app.handle_engine_event(&maolan_engine::message::Event::TrackMeters {
                track_name: track_name.clone(),
                output_db: output_db.clone(),
            });
        }
        assert_silent_descendants(&app);

        assert!(app.handle_response_track_action(&Action::TrackToggleMute("Guitars".into())));
        app.ui.mixer_visible = false;
        let _ = app.apply_meter_snapshot(&[], &stale_meters);
        let state = app.state.read().expect("state lock poisoned");
        for track in &state.tracks {
            assert!(track.meter_out_db.iter().all(|level| *level > -90.0));
        }
    }
}
