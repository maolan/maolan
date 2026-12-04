use super::{CLIENT, Maolan};
use crate::{
    consts::gui::{METER_DIRTY_EPSILON_DB, METER_QUANTIZE_STEP_DB},
    keyboard_shortcuts::{
        ShortcutAction, ShortcutBinding, ShortcutBindings, action_for_binding, binding_for,
    },
    message::Message,
    ui_timing::{
        METER_IDLE_UPDATE_INTERVAL, METER_UPDATE_INTERVAL, PLAYBACK_UI_UPDATE_INTERVAL,
        PLAYHEAD_MAX_UPDATE_INTERVAL, RECORDING_PREVIEW_PEAKS_UPDATE_INTERVAL,
        RECORDING_PREVIEW_UPDATE_INTERVAL, playhead_update_interval,
    },
};
use maolan_engine::message::Message as EngineMessage;
use maolan_widgets::iced::futures::{Stream, StreamExt, stream};
use maolan_widgets::iced::keyboard::Event as KeyEvent;
use maolan_widgets::iced::{Subscription, event, keyboard, mouse, window};
use std::collections::HashMap;
use std::time::Duration;
#[cfg(unix)]
use tokio::signal::unix::{SignalKind, signal};

impl Maolan {
    fn should_poll_meters(
        meter_surface_visible: bool,
        playing: bool,
        paused: bool,
        live_session_playing: bool,
        hw_out_meter_db: &[f32],
        track_meter_dbs: impl IntoIterator<Item = impl AsRef<[f32]>>,
    ) -> bool {
        if !meter_surface_visible {
            return false;
        }
        if playing || paused || live_session_playing {
            return true;
        }
        hw_out_meter_db.iter().any(|level| *level > -90.0)
            || track_meter_dbs
                .into_iter()
                .any(|meter_db| meter_db.as_ref().iter().any(|level| *level > -90.0))
    }

    pub fn subscription(&self) -> Subscription<Message> {
        fn quantize_meter_db(level_db: f32) -> f32 {
            let step = METER_QUANTIZE_STEP_DB;
            ((level_db / step).round() * step).clamp(-90.0, 20.0)
        }

        fn meter_changed(prev: &[f32], next: &[f32]) -> bool {
            if prev.len() != next.len() {
                return true;
            }
            prev.iter().zip(next.iter()).any(|(a, b)| {
                (quantize_meter_db(*a) - quantize_meter_db(*b)).abs() >= METER_DIRTY_EPSILON_DB
            })
        }

        fn listener() -> impl Stream<Item = Message> {
            stream::once(CLIENT.subscribe()).flat_map(|receiver| {
                #[cfg(unix)]
                let initial_messages = vec![
                    Message::RefreshLv2Plugins,
                    Message::RefreshVst3Plugins,
                    Message::RefreshClapPlugins,
                    #[cfg(target_os = "macos")]
                    Message::RefreshAuPlugins,
                ];
                #[cfg(not(unix))]
                let initial_messages =
                    vec![Message::RefreshVst3Plugins, Message::RefreshClapPlugins];
                let initial = stream::iter(initial_messages);
                initial.chain(stream::unfold(
                    (
                        receiver,
                        Vec::<f32>::new(),
                        HashMap::<String, Vec<f32>>::new(),
                    ),
                    |(mut rx, mut last_hw_out, mut last_meters)| async move {
                        loop {
                            match rx.recv().await {
                                Some(EngineMessage::Response(r)) => {
                                    return Some((
                                        Message::Response(r),
                                        (rx, last_hw_out, last_meters),
                                    ));
                                }
                                Some(EngineMessage::Event(e)) => {
                                    if let maolan_engine::message::Event::TrackMeters {
                                        track_name,
                                        output_db,
                                    } = &e
                                    {
                                        let should_forward = match last_meters.get(track_name) {
                                            Some(prev) => meter_changed(prev, output_db),
                                            None => true,
                                        };
                                        if !should_forward {
                                            continue;
                                        }
                                        last_meters.insert(track_name.clone(), output_db.clone());
                                    }
                                    return Some((
                                        Message::EngineEvent(e),
                                        (rx, last_hw_out, last_meters),
                                    ));
                                }
                                Some(EngineMessage::QueryReply(q)) => {
                                    if let maolan_engine::message::QueryReply::MeterSnapshot {
                                        hw_out_db,
                                        track_meters,
                                        ..
                                    } = &q
                                    {
                                        // Always forward meter snapshots so the GUI can
                                        // keep smoothing levels down even when the engine
                                        // has already reached silence (for example after
                                        // playback stops).
                                        last_hw_out.clear();
                                        last_hw_out.extend_from_slice(hw_out_db);
                                        last_meters.clear();
                                        last_meters.reserve(track_meters.len());
                                        for (track_name, output_db) in track_meters.iter() {
                                            last_meters
                                                .insert(track_name.clone(), output_db.clone());
                                        }
                                    }
                                    return Some((
                                        Message::EngineQueryReply(q),
                                        (rx, last_hw_out, last_meters),
                                    ));
                                }
                                Some(_) => {}
                                None => return None,
                            }
                        }
                    },
                ))
            })
        }
        let engine_sub = Subscription::run(listener);

        let current_view = self.state.read().expect("state lock poisoned").view.clone();
        let mut shortcut_overrides: Vec<_> = self
            .shortcut_overrides
            .iter()
            .map(|(action, binding)| (*action, binding.clone()))
            .collect();
        shortcut_overrides.sort_by_key(|(action, _)| *action);
        let capturing_shortcut = self.ui.shortcut_capture_action.is_some();
        let editor_connections_open = self.state.read().expect("state lock poisoned").view
            == crate::state::View::Workspace
            && self
                .state
                .read()
                .expect("state lock poisoned")
                .editor_connections
                .is_some();
        let keyboard_sub = keyboard::listen()
            .with((
                current_view.clone(),
                shortcut_overrides,
                capturing_shortcut,
                editor_connections_open,
            ))
            .map(
                |(
                    (current_view, shortcut_overrides, capturing_shortcut, editor_connections_open),
                    event,
                )| {
                    let shortcut_overrides: ShortcutBindings =
                        shortcut_overrides.into_iter().collect();
                    let close_connections_binding =
                        binding_for(&shortcut_overrides, ShortcutAction::CloseEditorConnections);
                    let close_connections = matches!(
                        &event,
                        KeyEvent::KeyPressed { key, modifiers, .. }
                            if ShortcutBinding::from_iced_key(key, *modifiers).as_ref()
                                == Some(&close_connections_binding)
                    );
                    if editor_connections_open && !capturing_shortcut && close_connections {
                        if matches!(current_view, crate::state::View::Piano) {
                            Message::Workspace
                        } else {
                            Message::EditorConnectionsClose
                        }
                    } else {
                        Self::keyboard_message(
                            event,
                            current_view,
                            &shortcut_overrides,
                            capturing_shortcut,
                        )
                    }
                },
            );

        // Text inputs capture Escape to clear focus, so the regular keyboard
        // listener never sees it while an input field is focused.
        let captured_escape_sub = event::listen_raw(|event, status, _window| {
            if status == maolan_widgets::iced::event::Status::Captured
                && matches!(
                    event,
                    maolan_widgets::iced::Event::Keyboard(KeyEvent::KeyPressed {
                        key: keyboard::Key::Named(keyboard::key::Named::Escape),
                        ..
                    })
                )
            {
                Some(Message::EscapePressed)
            } else {
                None
            }
        });

        let event_sub = event::listen_with(|event, status, _window| {
            // Finish active gestures even when a widget captures the release.
            if matches!(event, event::Event::Mouse(mouse::Event::ButtonReleased(_))) {
                return Some(Message::MouseReleased);
            }
            if status == event::Status::Captured {
                return None;
            }
            Some(match event {
                event::Event::Mouse(mouse_event) => match mouse_event {
                    mouse::Event::ButtonPressed(button) => Message::MousePressed(button),
                    mouse::Event::CursorMoved { .. } => Message::MouseMoved(mouse_event),
                    mouse::Event::ButtonReleased(_) => Message::MouseReleased,
                    _ => Message::None,
                },
                event::Event::Window(window::Event::Resized(size)) => Message::WindowResized(size),
                event::Event::Window(window::Event::CloseRequested) => {
                    Message::WindowCloseRequested
                }
                _ => Message::None,
            })
        });

        let shutdown_sub = Subscription::run(|| {
            stream::unfold((), |_| async move {
                #[cfg(unix)]
                {
                    let mut sigint = signal(SignalKind::interrupt()).ok()?;
                    let mut sigquit = signal(SignalKind::quit()).ok()?;
                    let mut sigterm = signal(SignalKind::terminate()).ok()?;
                    tokio::select! {
                        _ = sigint.recv() => Some((Message::WindowCloseRequested, ())),
                        _ = sigquit.recv() => Some((Message::WindowCloseRequested, ())),
                        _ = sigterm.recv() => Some((Message::WindowCloseRequested, ())),
                    }
                }
                #[cfg(not(unix))]
                {
                    tokio::signal::ctrl_c().await.ok()?;
                    Some((Message::WindowCloseRequested, ()))
                }
            })
        });

        // Live session playback reports playing=true with the timeline
        // transport stopped, which the paused derivation treats as paused;
        // live_session_playing is the reliable signal that session slot
        // runtimes need polling.
        let playback_sub = if (self.transport.playing
            && !self.transport.paused
            && self.ui.should_drive_playback_ui(&self.state))
            || self.transport.live_session_playing
        {
            // Redrawing is whole-window in iced, so the tick rate is the
            // redraw rate: fire it only as often as the playhead actually
            // moves a pixel, and barely at all when no playhead is visible.
            let playback_tick_interval = {
                let pps = self.pixels_per_sample().max(1.0e-6) as f64;
                let rate = self.transport.playback_rate_hz.max(1.0);
                match &current_view {
                    crate::state::View::Workspace => {
                        if !self.ui.tracks_visible && !self.ui.editor_visible {
                            PLAYHEAD_MAX_UPDATE_INTERVAL
                        } else if self.ui.editor_visible {
                            let origin = self.ui.editor_scroll_origin_samples as f64;
                            let visible = self.editor_visible_samples() as f64;
                            let sample = self.transport.transport_samples;
                            // A few pixels of slack so the playhead is not
                            // considered visible only after it enters.
                            let margin = 4.0 / pps;
                            if sample >= origin - margin && sample <= origin + visible + margin {
                                playhead_update_interval(pps, rate)
                            } else {
                                PLAYHEAD_MAX_UPDATE_INTERVAL
                            }
                        } else {
                            playhead_update_interval(pps, rate)
                        }
                    }
                    crate::state::View::Piano | crate::state::View::PitchCorrection => {
                        let piano_zoom_x =
                            self.state.read().expect("state lock poisoned").piano_zoom_x as f64;
                        playhead_update_interval(pps * piano_zoom_x, rate)
                    }
                    _ => PLAYBACK_UI_UPDATE_INTERVAL,
                }
            };
            maolan_widgets::iced::time::every(playback_tick_interval).map(|_| Message::PlaybackTick)
        } else {
            Subscription::none()
        };
        let should_poll_meters = {
            let state = self.state.read().expect("state lock poisoned");
            let meter_surface_visible = self.ui.mixer_visible
                || self.ui.tracks_visible
                || matches!(state.view, crate::state::View::Session);
            Self::should_poll_meters(
                meter_surface_visible,
                self.transport.playing,
                self.transport.paused,
                self.transport.live_session_playing,
                &state.hw_out_meter_db,
                state
                    .tracks
                    .iter()
                    .map(|track| track.meter_out_db.as_slice()),
            )
        };
        let meter_poll_sub = if should_poll_meters {
            // While transport runs, engine meter events and the playback tick
            // already drive redraws, so polling more often only adds
            // whole-window redraws on top; when idle the poll is the only
            // redraw source, so keep it smooth for meter decay.
            let meter_interval = if self.transport.playing || self.transport.live_session_playing {
                METER_UPDATE_INTERVAL
            } else {
                METER_IDLE_UPDATE_INTERVAL
            };
            maolan_widgets::iced::time::every(meter_interval).map(|_| Message::MeterPollTick)
        } else {
            Subscription::none()
        };
        let recording_preview_sub = if self.transport.playing
            && !self.transport.paused
            && self.transport.record_armed
            && self.rec.recording_preview_start_sample.is_some()
        {
            maolan_widgets::iced::time::every(RECORDING_PREVIEW_UPDATE_INTERVAL)
                .map(|_| Message::RecordingPreviewTick)
        } else {
            Subscription::none()
        };
        let recording_preview_peaks_sub = if self.transport.playing
            && !self.transport.paused
            && self.transport.record_armed
            && self.rec.recording_preview_start_sample.is_some()
        {
            maolan_widgets::iced::time::every(RECORDING_PREVIEW_PEAKS_UPDATE_INTERVAL)
                .map(|_| Message::RecordingPreviewPeaksTick)
        } else {
            Subscription::none()
        };
        let autosave_sub = maolan_widgets::iced::time::every(Duration::from_secs(15))
            .map(|_| Message::AutosaveSnapshotTick);
        let peak_rebuild_sub = if !self.pending.pending_peak_rebuilds.is_empty() {
            maolan_widgets::iced::time::every(Duration::from_millis(16))
                .map(|_| Message::DrainAudioPeakUpdates)
        } else {
            Subscription::none()
        };
        let hw_mixer_sub = {
            let state = self.state.read().expect("state lock poisoned");
            if matches!(state.view, crate::state::View::X32) {
                mixosc::app::subscription(&self.hw_mixer).map(Message::HwMixer)
            } else {
                Subscription::none()
            }
        };
        let audio_editor_sub = {
            let state = self.state.read().expect("state lock poisoned");
            if matches!(state.view, crate::state::View::AudioEditor) {
                maolan_editor::app::subscription(&self.audio_editor).map(Message::AudioEditor)
            } else {
                Subscription::none()
            }
        };
        Subscription::batch(vec![
            engine_sub,
            keyboard_sub,
            captured_escape_sub,
            event_sub,
            shutdown_sub,
            playback_sub,
            meter_poll_sub,
            autosave_sub,
            peak_rebuild_sub,
            recording_preview_sub,
            recording_preview_peaks_sub,
            audio_editor_sub,
            hw_mixer_sub,
        ])
    }

    fn keyboard_message(
        event: KeyEvent,
        current_view: crate::state::View,
        shortcut_overrides: &ShortcutBindings,
        capturing_shortcut: bool,
    ) -> Message {
        match event {
            KeyEvent::KeyPressed { key, modifiers, .. } => {
                if let Some(binding) = ShortcutBinding::from_iced_key(&key, modifiers) {
                    if capturing_shortcut {
                        return Message::ShortcutCaptured(binding);
                    }
                    if let Some(action) =
                        action_for_binding(&binding, shortcut_overrides, current_view.clone())
                    {
                        return action.message();
                    }
                }

                match key {
                    keyboard::Key::Named(keyboard::key::Named::Shift) => Message::ShiftPressed,
                    keyboard::Key::Named(keyboard::key::Named::Control) => {
                        if cfg!(target_os = "macos") {
                            Message::ControlPressed
                        } else {
                            Message::CtrlPressed
                        }
                    }
                    keyboard::Key::Named(keyboard::key::Named::Super)
                        if cfg!(target_os = "macos") =>
                    {
                        Message::CtrlPressed
                    }
                    keyboard::Key::Named(keyboard::key::Named::Alt)
                        if cfg!(target_os = "macos") =>
                    {
                        Message::AltPressed
                    }
                    _ => Message::None,
                }
            }
            KeyEvent::KeyReleased { key, .. } => match key {
                keyboard::Key::Named(keyboard::key::Named::Shift) => Message::ShiftReleased,
                keyboard::Key::Named(keyboard::key::Named::Control) => {
                    if cfg!(target_os = "macos") {
                        Message::ControlReleased
                    } else {
                        Message::CtrlReleased
                    }
                }
                keyboard::Key::Named(keyboard::key::Named::Super) if cfg!(target_os = "macos") => {
                    Message::CtrlReleased
                }
                keyboard::Key::Named(keyboard::key::Named::Alt) if cfg!(target_os = "macos") => {
                    Message::AltReleased
                }
                _ => Message::None,
            },
            _ => Message::None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Maolan;
    use crate::message::{Message, Show};
    use maolan_widgets::iced::keyboard::{self, Event as KeyEvent, Key, Modifiers, key::Named};

    #[test]
    fn polls_meters_while_playing() {
        assert!(Maolan::should_poll_meters(
            true,
            true,
            false,
            false,
            &[-90.0],
            [&[-90.0][..]]
        ));
    }

    #[test]
    fn polls_meters_while_paused() {
        assert!(Maolan::should_poll_meters(
            true,
            false,
            true,
            false,
            &[-90.0],
            [&[-90.0][..]]
        ));
    }

    #[test]
    fn polls_meters_during_live_session_play() {
        assert!(Maolan::should_poll_meters(
            true,
            false,
            false,
            true,
            &[-90.0],
            [&[-90.0][..]]
        ));
    }

    #[test]
    fn polls_meters_after_stop_when_hw_out_is_still_active() {
        assert!(Maolan::should_poll_meters(
            true,
            false,
            false,
            false,
            &[-24.0],
            [&[-90.0][..]]
        ));
    }

    #[test]
    fn polls_meters_after_stop_when_track_is_still_active() {
        assert!(Maolan::should_poll_meters(
            true,
            false,
            false,
            false,
            &[-90.0],
            [&[-18.0][..]]
        ));
    }

    #[test]
    fn stops_polling_meters_when_transport_is_stopped_and_all_meters_are_silent() {
        assert!(!Maolan::should_poll_meters(
            true,
            false,
            false,
            false,
            &[-90.0, -90.0],
            [&[-90.0, -90.0][..], &[-90.0][..]],
        ));
    }

    #[test]
    fn polls_meters_when_non_mixer_meter_surface_is_visible() {
        assert!(Maolan::should_poll_meters(
            true,
            false,
            false,
            false,
            &[-90.0],
            [&[-12.0][..]],
        ));
    }

    #[test]
    fn does_not_poll_meters_when_no_meter_surface_is_visible() {
        assert!(!Maolan::should_poll_meters(
            false,
            true,
            false,
            false,
            &[0.0],
            [&[0.0][..]],
        ));
    }

    fn keyboard_message(event: KeyEvent, view: crate::state::View) -> Message {
        Maolan::keyboard_message(
            event,
            view,
            &crate::keyboard_shortcuts::ShortcutBindings::new(),
            false,
        )
    }

    #[test]
    fn keyboard_shortcuts_map_to_transport_actions() {
        let view = crate::state::View::Workspace;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("r".into()),
                    modified_key: Key::Character("r".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyR),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::COMMAND,
                    text: Some("r".into()),
                    repeat: false,
                },
                view.clone()
            ),
            Message::TransportRecordToggle
        ));

        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("l".into()),
                    modified_key: Key::Character("l".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyL),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::COMMAND,
                    text: Some("l".into()),
                    repeat: false,
                },
                view.clone()
            ),
            Message::TransportPanic
        ));

        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Named(Named::Home),
                    modified_key: Key::Named(Named::Home),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Home),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: None,
                    repeat: false,
                },
                view.clone()
            ),
            Message::JumpToStart
        ));

        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Named(Named::End),
                    modified_key: Key::Named(Named::End),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::End),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: None,
                    repeat: false,
                },
                view
            ),
            Message::JumpToEnd
        ));
    }

    #[test]
    fn t_toggles_metronome() {
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("t".into()),
                    modified_key: Key::Character("t".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyT),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: Some("t".into()),
                    repeat: false,
                },
                crate::state::View::Workspace
            ),
            Message::ToggleMetronome
        ));
    }

    #[test]
    fn number_keys_switch_views_and_tab_does_nothing() {
        let cases = [
            ("1", keyboard::key::Code::Digit1, Message::Workspace),
            ("2", keyboard::key::Code::Digit2, Message::Connections),
            ("3", keyboard::key::Code::Digit3, Message::MixOSC),
            ("4", keyboard::key::Code::Digit4, Message::Session),
        ];
        for (key, code, expected) in cases {
            let message = keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character(key.into()),
                    modified_key: Key::Character(key.into()),
                    physical_key: keyboard::key::Physical::Code(code),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: Some(key.into()),
                    repeat: false,
                },
                crate::state::View::Workspace,
            );
            assert_eq!(
                std::mem::discriminant(&message),
                std::mem::discriminant(&expected)
            );
        }

        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Named(Named::Tab),
                    modified_key: Key::Named(Named::Tab),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Tab),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: None,
                    repeat: false,
                },
                crate::state::View::Workspace
            ),
            Message::None
        ));
    }

    #[test]
    fn s_in_workspace_toggles_shortcuts_pane() {
        let view = crate::state::View::Workspace;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("s".into()),
                    modified_key: Key::Character("s".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyS),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: Some("s".into()),
                    repeat: false,
                },
                view
            ),
            Message::ToggleShortcutsPane
        ));
    }

    #[test]
    fn g_toggles_clip_groove_outside_piano_roll() {
        let event = KeyEvent::KeyPressed {
            key: Key::Character("g".into()),
            modified_key: Key::Character("g".into()),
            physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyG),
            location: keyboard::Location::Standard,
            modifiers: Modifiers::default(),
            text: Some("g".into()),
            repeat: false,
        };
        assert!(matches!(
            keyboard_message(event.clone(), crate::state::View::Workspace),
            Message::ClipGrooveToggleSelected
        ));
        assert!(matches!(
            keyboard_message(event, crate::state::View::Piano),
            Message::PianoGrooveSelectedNotes
        ));
    }

    #[test]
    fn c_in_workspace_toggles_clips_pane() {
        let view = crate::state::View::Workspace;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("c".into()),
                    modified_key: Key::Character("c".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyC),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: Some("c".into()),
                    repeat: false,
                },
                view
            ),
            Message::ToggleClipsPane
        ));
    }

    #[test]
    fn x_in_workspace_toggles_cut_indicator() {
        let view = crate::state::View::Workspace;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("x".into()),
                    modified_key: Key::Character("x".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyX),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::default(),
                    text: Some("x".into()),
                    repeat: false,
                },
                view
            ),
            Message::ToggleCutIndicator
        ));
    }

    #[test]
    fn ctrl_t_in_workspace_opens_add_track_modal() {
        let view = crate::state::View::Workspace;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("t".into()),
                    modified_key: Key::Character("t".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyT),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::COMMAND,
                    text: Some("t".into()),
                    repeat: false,
                },
                view
            ),
            Message::Show(crate::message::Show::AddTrack)
        ));
    }

    #[test]
    fn ctrl_t_in_session_opens_add_track_modal() {
        let view = crate::state::View::Session;
        assert!(matches!(
            keyboard_message(
                KeyEvent::KeyPressed {
                    key: Key::Character("t".into()),
                    modified_key: Key::Character("t".into()),
                    physical_key: keyboard::key::Physical::Code(keyboard::key::Code::KeyT),
                    location: keyboard::Location::Standard,
                    modifiers: Modifiers::COMMAND,
                    text: Some("t".into()),
                    repeat: false,
                },
                view
            ),
            Message::Show(Show::AddTrack)
        ));
    }
}
