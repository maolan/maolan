use crate::{
    consts::message_lists::SNAP_MODE_ALL,
    consts::workspace::MIDI_CLIP_BORDER,
    icon::metronome::metronome,
    message::{Message, SnapMode},
    state::View,
};
use maolan_engine::message::GlobalMidiLearnTarget;
use maolan_widgets::iced::{
    Alignment, Background, Border, Color, Length, Theme,
    widget::{Id, Space, button, container, mouse_area, pick_list, row, text, text_input, tooltip},
};
use maolan_widgets::iced_fonts::lucide::{
    audio_lines, brackets, cable, circle, fast_forward, hand, pause, play, radio, repeat, rewind,
    sliders_vertical, square, volume_x,
};
#[derive(Debug, Default)]
pub struct Toolbar;

#[derive(Debug, Clone, Default)]
pub struct ToolbarViewState {
    pub playing: bool,
    pub paused: bool,
    pub live_session_playing: bool,
    pub recording: bool,
    pub metronome_enabled: bool,
    pub has_session_end: bool,
    pub has_loop_range: bool,
    pub loop_enabled: bool,
    pub has_punch_range: bool,
    pub punch_enabled: bool,
    pub snap_mode: SnapMode,
    pub midi_editor_active: bool,
    pub midi_snap_mode: SnapMode,
    pub step_recording_active: bool,
    pub tempo_input: String,
    pub follows_midi_clock: bool,
    pub tsig_num_input: String,
    pub tsig_denom_input: String,
    pub playhead_time_label: String,
    pub playhead_bar: u64,
    pub playhead_beat: u64,
    pub active_view: Option<View>,
    pub connections_zoom_visible: bool,
}

impl Toolbar {
    pub fn tempo_input_id() -> Id {
        Id::new("tempo-input")
    }

    pub fn new() -> Self {
        Self
    }
    pub fn update(&mut self, _message: &Message) {}

    fn button_style(
        enabled: bool,
        active: bool,
        active_color: Color,
    ) -> impl Fn(&Theme, button::Status) -> button::Style + Copy {
        move |theme: &Theme, _status: button::Status| {
            let status = if enabled {
                button::Status::Active
            } else {
                button::Status::Disabled
            };
            let mut style = button::secondary(theme, status);
            style.border.radius = 3.0.into();
            style.border.width = 1.0;
            style.border.color = Color::BLACK;
            style.text_color = if enabled {
                Color::from_rgb(0.92, 0.92, 0.92)
            } else {
                Color::from_rgba(0.92, 0.92, 0.92, 0.45)
            };
            style.background = Some(Background::Color(if active {
                active_color
            } else {
                Color::TRANSPARENT
            }));
            style
        }
    }

    pub fn view(&self, view_state: ToolbarViewState) -> maolan_widgets::iced::Element<'_, Message> {
        if matches!(view_state.active_view, Some(View::AudioEditor)) {
            let playing = view_state.playing && !view_state.paused;
            return maolan_editor::app::toolbar_with_playhead(
                view_state.playhead_time_label,
                playing,
            )
            .map(Message::AudioEditor);
        }

        let play_active =
            (view_state.playing && !view_state.paused) || view_state.live_session_playing;
        let pause_active = view_state.playing && view_state.paused;
        let stop_active = !view_state.playing && !view_state.paused;
        let rec_active = view_state.recording;
        let metronome_active = view_state.metronome_enabled;
        let loop_active = view_state.has_loop_range && view_state.loop_enabled;
        let punch_active = view_state.has_punch_range && view_state.punch_enabled;
        fn with_tooltip<'a>(
            element: maolan_widgets::iced::Element<'a, Message>,
            label: impl Into<String>,
        ) -> maolan_widgets::iced::Element<'a, Message> {
            tooltip(
                element,
                container(text(label.into()).size(12))
                    .padding([4, 8])
                    .style(|_theme: &Theme| container::Style {
                        text_color: Some(Color::from_rgb(0.94, 0.94, 0.94)),
                        background: Some(Background::Color(Color::from_rgba(
                            0.08, 0.08, 0.08, 0.96,
                        ))),
                        border: Border {
                            color: Color::from_rgba(0.32, 0.32, 0.32, 1.0),
                            width: 1.0,
                            radius: 3.0.into(),
                        },
                        ..container::Style::default()
                    }),
                tooltip::Position::Bottom,
            )
            .gap(4)
            .into()
        }
        fn with_hint<'a>(
            element: maolan_widgets::iced::Element<'a, Message>,
            hint: &'static str,
            right_press: Option<Message>,
        ) -> maolan_widgets::iced::Element<'a, Message> {
            let mut area = mouse_area(element)
                .on_enter(Message::ShortcutsHint(Some(hint.to_string())))
                .on_exit(Message::ShortcutsHint(None));
            if let Some(msg) = right_press {
                area = area.on_right_press(msg);
            }
            let label = if cfg!(target_os = "macos") {
                hint.replace("Ctrl", "Cmd")
            } else {
                hint.to_string()
            };
            with_tooltip(area.into(), label)
        }
        let play_button = with_hint(
            button(play())
                .style(Self::button_style(
                    true,
                    play_active,
                    Color::from_rgba(0.2, 0.7, 0.35, 0.35),
                ))
                .on_press(Message::TransportPlay)
                .into(),
            "Space: Play/stop",
            Some(Message::GlobalMidiLearnArm {
                target: GlobalMidiLearnTarget::PlayPause,
            }),
        );
        let pause_button = with_hint(
            button(pause())
                .style(Self::button_style(
                    true,
                    pause_active,
                    Color::from_rgba(0.85, 0.7, 0.1, 0.35),
                ))
                .on_press(Message::TransportPause)
                .into(),
            "Shift+Space: Pause",
            None,
        );
        let loop_button = with_tooltip(
            if view_state.has_loop_range {
                button(repeat())
                    .style(Self::button_style(
                        view_state.has_loop_range,
                        loop_active,
                        Color::from_rgba(0.2, 0.55, 0.9, 0.35),
                    ))
                    .on_press(Message::ToggleLoop)
                    .into()
            } else {
                button(repeat())
                    .style(Self::button_style(
                        view_state.has_loop_range,
                        loop_active,
                        Color::from_rgba(0.2, 0.55, 0.9, 0.35),
                    ))
                    .into()
            },
            "Toggle loop",
        );
        let punch_button = with_tooltip(
            if view_state.has_punch_range {
                button(brackets())
                    .style(Self::button_style(
                        view_state.has_punch_range,
                        punch_active,
                        Color::from_rgba(0.85, 0.25, 0.25, 0.4),
                    ))
                    .on_press(Message::TogglePunch)
                    .into()
            } else {
                button(brackets())
                    .style(Self::button_style(
                        view_state.has_punch_range,
                        punch_active,
                        Color::from_rgba(0.85, 0.25, 0.25, 0.4),
                    ))
                    .into()
            },
            "Toggle punch",
        );
        let metronome_button = with_tooltip(
            button(metronome())
                .style(Self::button_style(
                    true,
                    metronome_active,
                    Color::from_rgba(0.15, 0.65, 0.9, 0.35),
                ))
                .on_press(Message::ToggleMetronome)
                .into(),
            "Toggle metronome",
        );
        let readout_style = |_theme: &Theme| container::Style {
            text_color: Some(Color::from_rgb(0.92, 0.92, 0.92)),
            background: Some(Background::Color(Color::from_rgba(0.10, 0.10, 0.10, 1.0))),
            border: Border {
                color: Color::from_rgba(0.28, 0.28, 0.28, 1.0),
                width: 1.0,
                radius: 2.0.into(),
            },
            ..container::Style::default()
        };
        row![
            row![
                metronome_button,
                with_hint(
                    button(rewind())
                        .style(Self::button_style(true, false, Color::TRANSPARENT))
                        .on_press(Message::JumpToStart)
                        .into(),
                    "Home: Rewind to start",
                    None,
                ),
                play_button,
                pause_button,
                with_hint(
                    button(square())
                        .style(Self::button_style(
                            true,
                            stop_active,
                            Color::from_rgba(0.45, 0.45, 0.45, 0.35)
                        ))
                        .on_press(Message::TransportStop)
                        .into(),
                    "Space: Play/stop",
                    Some(Message::GlobalMidiLearnArm {
                        target: GlobalMidiLearnTarget::Stop,
                    }),
                ),
                with_hint(
                    button(volume_x())
                        .style(Self::button_style(
                            true,
                            false,
                            Color::from_rgba(0.85, 0.45, 0.1, 0.35)
                        ))
                        .on_press(Message::TransportPanic)
                        .into(),
                    "Ctrl+L: MIDI panic",
                    None,
                ),
                with_hint(
                    button(circle())
                        .style(Self::button_style(
                            true,
                            rec_active,
                            Color::from_rgba(0.9, 0.15, 0.15, 0.45)
                        ))
                        .on_press(Message::TransportRecordToggle)
                        .into(),
                    "Ctrl+R: Record arm toggle",
                    Some(Message::GlobalMidiLearnArm {
                        target: GlobalMidiLearnTarget::RecordToggle,
                    }),
                ),
                loop_button,
                punch_button,
                if view_state.has_session_end {
                    with_hint(
                        button(fast_forward())
                            .style(Self::button_style(true, false, Color::TRANSPARENT))
                            .on_press(Message::JumpToEnd)
                            .into(),
                        "End: Rewind to end",
                        None,
                    )
                } else {
                    with_tooltip(
                        button(fast_forward())
                            .style(Self::button_style(false, false, Color::TRANSPARENT))
                            .into(),
                        "Jump to end",
                    )
                },
                if view_state.midi_editor_active {
                    pick_list(
                        &SNAP_MODE_ALL[..],
                        Some(view_state.midi_snap_mode),
                        Message::SetMidiSnapMode,
                    )
                } else {
                    pick_list(
                        &SNAP_MODE_ALL[..],
                        Some(view_state.snap_mode),
                        Message::SetSnapMode,
                    )
                },
                {
                    let step_button: maolan_widgets::iced::Element<'_, Message> =
                        if view_state.midi_editor_active {
                            with_tooltip(
                                button(text("Step").size(11))
                                    .style(Self::button_style(
                                        view_state.step_recording_active,
                                        false,
                                        Color::TRANSPARENT,
                                    ))
                                    .on_press(Message::ToggleStepRecording)
                                    .into(),
                                "Toggle step recording",
                            )
                        } else {
                            Space::new().into()
                        };
                    step_button
                },
                {
                    let input = text_input("BPM", &view_state.tempo_input)
                        .id(Self::tempo_input_id())
                        .width(Length::Fixed(72.0));
                    if view_state.follows_midi_clock {
                        input
                    } else {
                        input
                            .on_input(Message::TempoInputChanged)
                            .on_submit(Message::TempoInputCommit)
                    }
                },
                with_tooltip(
                    button(hand())
                        .style(Self::button_style(true, false, Color::TRANSPARENT))
                        .on_press(Message::TapTempo)
                        .width(Length::Fixed(40.0))
                        .into(),
                    "Tap tempo",
                ),
                text_input("Num", &view_state.tsig_num_input)
                    .on_input(Message::TimeSignatureNumeratorInputChanged)
                    .on_submit(Message::TimeSignatureInputCommit)
                    .width(Length::Fixed(44.0)),
                text_input("Den", &view_state.tsig_denom_input)
                    .on_input(Message::TimeSignatureDenominatorInputChanged)
                    .on_submit(Message::TimeSignatureInputCommit)
                    .width(Length::Fixed(44.0)),
                container(
                    row![
                        text(view_state.playhead_time_label)
                            .size(16)
                            .color(MIDI_CLIP_BORDER),
                    ]
                    .spacing(4),
                )
                .padding([5, 8])
                .style(readout_style),
                container(
                    row![
                        text(view_state.playhead_bar.to_string())
                            .size(16)
                            .color(MIDI_CLIP_BORDER),
                        text(" / ").size(16),
                        text(view_state.playhead_beat.to_string())
                            .size(16)
                            .color(MIDI_CLIP_BORDER),
                    ]
                    .spacing(0),
                )
                .padding([5, 8])
                .style(readout_style)
            ]
            .spacing(3)
            .align_y(Alignment::Center)
            .width(Length::Fill),
            {
                let zoom_buttons: maolan_widgets::iced::Element<'_, Message> =
                    if view_state.connections_zoom_visible {
                        row![
                            with_tooltip(
                                button(text("−").size(18))
                                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                                    .on_press(Message::ConnectionsZoomOut)
                                    .into(),
                                "Zoom out",
                            ),
                            with_tooltip(
                                button(text("↺").size(16))
                                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                                    .on_press(Message::ConnectionsZoomReset)
                                    .into(),
                                "Reset zoom",
                            ),
                            with_tooltip(
                                button(text("+").size(18))
                                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                                    .on_press(Message::ConnectionsZoomIn)
                                    .into(),
                                "Zoom in",
                            ),
                            Space::new().width(4.0),
                        ]
                        .spacing(2)
                        .into()
                    } else {
                        Space::new().into()
                    };
                zoom_buttons
            },
            with_tooltip(
                button(audio_lines())
                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                    .on_press(Message::Workspace)
                    .into(),
                "Workspace",
            ),
            with_tooltip(
                button(cable())
                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                    .on_press(Message::Connections)
                    .into(),
                "Connections",
            ),
            with_tooltip(
                button(sliders_vertical())
                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                    .on_press(Message::MixOSC)
                    .into(),
                "Mixer control",
            ),
            with_tooltip(
                button(radio())
                    .style(Self::button_style(true, false, Color::TRANSPARENT))
                    .on_press(Message::Session)
                    .into(),
                "Session view",
            ),
        ]
        .align_y(Alignment::Center)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_is_a_no_op() {
        let mut toolbar = Toolbar::new();

        toolbar.update(&Message::TransportPlay);
    }

    #[test]
    fn toolbar_new_creates_instance() {
        let toolbar = Toolbar::new();

        let _ = &toolbar;
    }

    #[test]
    fn toolbar_default_creates_instance() {
        let toolbar: Toolbar = Default::default();
        let _ = &toolbar;
    }

    #[test]
    fn toolbar_view_state_defaults() {
        let state = ToolbarViewState::default();
        assert!(!state.playing);
        assert!(!state.paused);
        assert!(!state.recording);
        assert!(!state.metronome_enabled);
        assert!(!state.has_session_end);
        assert!(!state.has_loop_range);
        assert!(!state.loop_enabled);
        assert!(!state.has_punch_range);
        assert!(!state.punch_enabled);
    }

    #[test]
    fn button_style_returns_style_fn() {
        let _style_fn = Toolbar::button_style(true, false, Color::TRANSPARENT);
    }
}
