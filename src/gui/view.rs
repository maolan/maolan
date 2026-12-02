use super::{LogHighlight, LogHighlightSettings, Maolan, last_message_status_text};
use crate::{
    clips_pane::ClipsPane,
    connections,
    consts::{MAX_TEMPO_BPM, MIN_TEMPO_BPM, state_ids::METRONOME_TRACK_ID},
    menu::MenuViewState,
    message::{Message, Show},
    session_view::SessionView,
    state::View,
    toolbar::ToolbarViewState,
    workspace::WorkspaceViewArgs,
};
use maolan_widgets::clip::AudioClip as AudioClipWidget;
use maolan_widgets::iced::{
    Alignment, Border, Color, Length, Theme,
    advanced::text::{Highlighter, highlighter},
    widget::{
        Space, Stack, button, column, container, mouse_area, progress_bar, row, scrollable, text,
        text_editor, text_input,
    },
};
use std::ops::Range;

struct LogHighlighter {
    settings: LogHighlightSettings,
    current_line: usize,
}

impl Highlighter for LogHighlighter {
    type Settings = LogHighlightSettings;
    type Highlight = LogHighlight;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Self::Highlight)>;

    fn new(settings: &Self::Settings) -> Self {
        Self {
            settings: settings.clone(),
            current_line: 0,
        }
    }

    fn update(&mut self, new_settings: &Self::Settings) {
        self.settings = new_settings.clone();
        self.current_line = 0;
    }

    fn change_line(&mut self, line: usize) {
        self.current_line = line;
    }

    fn highlight_line(&mut self, _line: &str) -> Self::Iterator<'_> {
        let highlights = self
            .settings
            .lines
            .get(self.current_line)
            .cloned()
            .unwrap_or_default();
        self.current_line = self.current_line.saturating_add(1);
        highlights.into_iter()
    }

    fn current_line(&self) -> usize {
        self.current_line
    }
}

fn log_highlight_format(
    highlight: &LogHighlight,
    _theme: &Theme,
) -> highlighter::Format<maolan_widgets::iced::Font> {
    highlighter::Format {
        color: Some(highlight.color),
        font: None,
    }
}

impl Maolan {
    fn log_window(&self) -> maolan_widgets::iced::Element<'_, Message> {
        container(
            column![
                row![
                    text("Log").size(18),
                    button("Close").on_press(Message::ToggleLogVisibility),
                ]
                .spacing(12),
                text_editor(&self.ui.log_viewer_content)
                    .on_action(Message::LogViewAction)
                    .highlight_with::<LogHighlighter>(
                        self.ui.log_viewer_highlights.clone(),
                        log_highlight_format,
                    )
                    .height(Length::Fill),
            ]
            .spacing(12),
        )
        .padding(16)
        .width(Length::Fixed(560.0))
        .height(Length::Fixed(320.0))
        .style(|theme: &maolan_widgets::iced::Theme| {
            let palette = theme.extended_palette();
            maolan_widgets::iced::widget::container::Style {
                background: Some(maolan_widgets::iced::Background::Color(Color::from_rgba(
                    palette.background.strong.color.r,
                    palette.background.strong.color.g,
                    palette.background.strong.color.b,
                    0.97,
                ))),
                border: Border::default()
                    .rounded(8.0)
                    .width(1.0)
                    .color(Color::from_rgba(
                        palette.background.strong.text.r,
                        palette.background.strong.text.g,
                        palette.background.strong.text.b,
                        0.2,
                    )),
                text_color: Some(palette.background.strong.text),
                ..Default::default()
            }
        })
        .into()
    }

    fn wrap_with_log_window<'a>(
        &'a self,
        content: maolan_widgets::iced::Element<'a, Message>,
    ) -> maolan_widgets::iced::Element<'a, Message> {
        if !self.ui.show_log_window && !self.transfer.export_in_progress {
            return content;
        }
        let mut layers = vec![content];
        if self.ui.show_log_window && !self.transfer.export_in_progress {
            let overlay = container(self.log_window())
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(24)
                .align_x(maolan_widgets::iced::alignment::Horizontal::Right)
                .align_y(maolan_widgets::iced::alignment::Vertical::Bottom);
            layers.push(overlay.into());
        }
        if self.transfer.export_in_progress {
            let blocker = container(button("Cancel").on_press(Message::Cancel))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(maolan_widgets::iced::Background::Color(Color::from_rgba(
                        0.0, 0.0, 0.0, 0.3,
                    ))),
                    ..Default::default()
                });
            layers.push(
                mouse_area(blocker)
                    .on_press(Message::None)
                    .on_right_press(Message::None)
                    .on_middle_press(Message::None)
                    .on_scroll(|_| Message::None)
                    .into(),
            );
        }
        Stack::with_children(layers).into()
    }

    fn playhead_bar_beat(&self, state: &crate::state::StateData, sample: usize) -> (u64, u64) {
        let mut bpm = self
            .transport
            .external_tempo_bpm
            .unwrap_or_else(|| {
                state
                    .tempo_points
                    .iter()
                    .rfind(|p| p.sample == 0)
                    .map(|p| p.bpm)
                    .unwrap_or(state.tempo)
            })
            .clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM);
        let (mut numerator, mut denominator) = state
            .time_signature_points
            .iter()
            .rfind(|p| p.sample == 0)
            .map(|p| (p.numerator.max(1), p.denominator.max(1)))
            .unwrap_or((
                state.time_signature_num.max(1),
                state.time_signature_denom.max(1),
            ));

        let mut tempo_idx = state.tempo_points.partition_point(|p| p.sample == 0);
        let mut tsig_idx = state
            .time_signature_points
            .partition_point(|p| p.sample == 0);

        let mut cursor = 0usize;
        let mut bar_number = 0u64;
        let mut bar_progress_quarters = 0.0_f64;

        while cursor < sample {
            let next_tempo = if self.transport.external_tempo_bpm.is_some() {
                usize::MAX
            } else {
                state
                    .tempo_points
                    .get(tempo_idx)
                    .map(|p| p.sample)
                    .unwrap_or(usize::MAX)
            };
            let next_tsig = state
                .time_signature_points
                .get(tsig_idx)
                .map(|p| p.sample)
                .unwrap_or(usize::MAX);
            let next_change = next_tempo.min(next_tsig).min(sample);
            let segment_len = next_change.saturating_sub(cursor);

            if segment_len > 0 {
                let samples_per_quarter = (self.transport.playback_rate_hz.max(1.0) * 60.0
                    / bpm.max(1.0) as f64)
                    .max(1.0);
                let segment_quarters = segment_len as f64 / samples_per_quarter;
                let quarters_per_bar =
                    (numerator.max(1) as f64 * (4.0 / denominator.max(1) as f64)).max(1.0e-9);
                let total_quarters = bar_progress_quarters + segment_quarters;
                let advanced_bars = (total_quarters / quarters_per_bar).floor() as u64;
                bar_number = bar_number.saturating_add(advanced_bars);
                bar_progress_quarters = total_quarters - advanced_bars as f64 * quarters_per_bar;
            }

            cursor = next_change;

            while let Some(point) = state.tempo_points.get(tempo_idx) {
                if point.sample != cursor {
                    break;
                }
                bpm = point.bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM);
                tempo_idx += 1;
            }
            while let Some(point) = state.time_signature_points.get(tsig_idx) {
                if point.sample != cursor {
                    break;
                }
                numerator = point.numerator.max(1);
                denominator = point.denominator.max(1);
                tsig_idx += 1;
            }
        }

        let beat_len_quarters = (4.0 / denominator.max(1) as f64).max(1.0e-9);
        let beat = ((bar_progress_quarters / beat_len_quarters).floor() as u64)
            .min(numerator.max(1) as u64 - 1)
            + 1;
        (bar_number, beat)
    }

    pub fn view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let _timing = super::timing_trace::Span::new("view", None);
        if self.session_ops.session_restore_in_progress {
            return self.wrap_with_log_window(
                container(text("Loading session: restoring plugins and connections…"))
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .into(),
            );
        }
        let state = self.state.read().expect("state lock poisoned");
        if state.hw_loaded {
            if self.clip_rename.is_open() {
                return self.wrap_with_log_window(self.clip_rename.view());
            }
            if self.track_rename.is_open() {
                return self.wrap_with_log_window(self.track_rename.view());
            }
            if self.scene_rename.is_open() {
                return self.wrap_with_log_window(self.scene_rename.view());
            }
            if self.track_template_save.is_open() {
                return self.wrap_with_log_window(self.track_template_save.view());
            }
            if self.template_save.is_open() {
                return self.wrap_with_log_window(self.template_save.view());
            }
            if self.apply_template.is_open() {
                return self.wrap_with_log_window(self.apply_template.view());
            }
            if self.modulator_target_dialog.is_open() {
                return self.wrap_with_log_window(self.modulator_target_dialog.view());
            }
            match self.modal {
                Some(Show::ExportSettings) => {
                    self.wrap_with_log_window(self.export_settings_view())
                }
                Some(Show::SessionMetadata) => {
                    self.wrap_with_log_window(self.session_metadata_view())
                }
                Some(Show::BranchManager) => self.wrap_with_log_window(self.branch_manager_view()),
                Some(Show::BranchTrackList(ref branch)) => {
                    self.wrap_with_log_window(self.branch_track_list_view(branch))
                }
                Some(Show::Preferences) => self.wrap_with_log_window(self.preferences_view()),
                Some(Show::AutosaveRecovery) => {
                    self.wrap_with_log_window(self.autosave_recovery_view())
                }
                Some(Show::UnsavedChanges) => {
                    self.wrap_with_log_window(self.unsaved_changes_view())
                }
                Some(Show::About) => self.wrap_with_log_window(self.about_view()),
                Some(Show::TrackColor { ref track_name }) => {
                    self.wrap_with_log_window(self.track_color_view(track_name.clone()))
                }
                Some(Show::MpeConfig { ref track_name }) => {
                    self.wrap_with_log_window(self.mpe_config_view(track_name.clone()))
                }
                #[cfg(unix)]
                Some(Show::TrackPluginList) => {
                    self.wrap_with_log_window(self.plugin_scan.track_plugin_list_view(&self.state))
                }
                #[cfg(windows)]
                Some(Show::TrackPluginList) => {
                    self.wrap_with_log_window(self.plugin_scan.track_plugin_list_view(&self.state))
                }
                Some(Show::GenericPluginView { .. }) => {
                    self.wrap_with_log_window(self.generic_plugin_view())
                }
                _ => {
                    let view_kind = state.view.clone();
                    let shift_pressed = state.shift;
                    let has_session_end = state
                        .tracks
                        .iter()
                        .filter(|track| track.name != METRONOME_TRACK_ID)
                        .any(|track| !track.audio.clips.is_empty() || !track.midi.clips.is_empty());
                    let playhead_sample = self.transport.transport_samples.max(0.0) as usize;
                    let playhead_seconds =
                        playhead_sample as f64 / self.transport.playback_rate_hz.max(1.0);
                    let minutes = (playhead_seconds / 60.0).floor() as u64;
                    let seconds = (playhead_seconds % 60.0).floor() as u64;
                    let millis = (playhead_seconds.fract() * 1000.0) as u64;
                    let playhead_time_label = format!("{minutes:02}:{seconds:02}.{millis:03}");
                    let (playhead_bar, playhead_beat) =
                        self.playhead_bar_beat(&state, playhead_sample);
                    let show_marker_dialog = self.track_marker.is_open();
                    let shortcuts_hint = state.shortcuts_hint.clone();
                    {
                        let mut cache = self.ui.status_message_cache.borrow_mut();
                        if *cache != state.message {
                            *cache = state.message.clone();
                        }
                    }
                    let plugin_graph_clip = state.plugin_graph_clip.clone();
                    let connections_folder = state.connections_folder.clone();
                    let session_view_connections_active = state.session_view_connections.is_some();
                    let editor_connections_active =
                        state.editor_connections.is_some() && self.ui.editor_visible;
                    let clip_header = plugin_graph_clip.as_ref().map(|target| {
                        let clip_label = state
                            .tracks
                            .iter()
                            .find(|t| t.name == target.track_name)
                            .and_then(|t| t.audio.clips.get(target.clip_idx))
                            .map(|c| AudioClipWidget::<Message>::clean_name(&c.name))
                            .unwrap_or_else(|| format!("clip {}", target.clip_idx));
                        format!("Clip: {}", clip_label)
                    });
                    let clips_pane = if self.ui.clips_pane_visible {
                        Some(ClipsPane::view(
                            &state.tracks,
                            &state.session,
                            &state.unused_audio_clips,
                            &state.unused_midi_clips,
                            &state.selected,
                        ))
                    } else {
                        None
                    };
                    drop(state);

                    let view = match view_kind {
                        View::Workspace => self.workspace.view(WorkspaceViewArgs {
                            session_root: self.session_dir.as_ref(),
                            playhead_samples: Some(self.transport.transport_samples),
                            transport_active: self.transport.playing,
                            pixels_per_sample: self.pixels_per_sample(),
                            beat_pixels: self.beat_pixels(),
                            samples_per_bar: self.transport.samples_per_bar(&self.state),
                            loop_range_samples: self.transport.loop_range_samples,
                            session_range_samples: self.transport.session_range_samples,
                            punch_range_samples: self.transport.punch_range_samples,
                            snap_mode: self.timing.snap_mode,
                            samples_per_beat: self.transport.samples_per_beat(&self.state),
                            zoom_visible_bars: self.ui.zoom_visible_bars,
                            editor_scroll_x: self.ui.editor_scroll_x,
                            mixer_scroll_x: self.ui.mixer_scroll_x,
                            window_width: self.size.width,
                            window_height: self.size.height,
                            editor_scroll_y: self.ui.editor_scroll_y,
                            tracks_filter: &self.ui.tracks_filter,
                            track_drag_active: self.track.is_some(),
                            session_slot_drag_active: self.drag.dragging_session_slot.is_some(),
                            tracks_resize_hovered: self.ui.tracks_resize_hovered,
                            mixer_resize_hovered: self.ui.mixer_resize_hovered,
                            tracks_visible: self.ui.tracks_visible,
                            editor_visible: self.ui.editor_visible,
                            mixer_visible: self.ui.mixer_visible,
                            active_clip_drag: self.drag.clip.as_ref(),
                            active_clip_target_track: self
                                .drag
                                .clip_preview_target_track
                                .as_deref(),
                            active_clip_target_valid: self.drag.clip_preview_target_valid,
                            active_clip_snap_adjust_samples: self
                                .drag
                                .clip_preview_snap_adjust_samples,
                            active_clip_snap_targets: &self.drag.clip_snap_targets,
                            recording_preview_bounds: self.recording_preview_bounds(),
                            recording_preview_peaks: Some(&self.rec.recording_preview_peaks),
                            midi_clip_previews: Some(&self.transport.midi_clip_previews),
                            step_recording_active: false,
                            step_recording_cursor_samples: 0,
                            shift_pressed,
                            selected_tempo_points: self
                                .timing
                                .selected_tempo_points
                                .iter()
                                .copied()
                                .collect(),
                            selected_time_signature_points: self
                                .timing
                                .selected_time_signature_points
                                .iter()
                                .copied()
                                .collect(),
                            mixer_level_edit_track: self.mixer_level_edit_track.as_deref(),
                            mixer_level_edit_input: &self.mixer_level_edit_input,
                            sample_rate: self.transport.playback_rate_hz,
                            modulators_pane_visible: self.ui.modulators_pane_visible,
                            selected_modulator: self
                                .selected_modulator_id
                                .and_then(|id| self.modulators.iter().find(|m| m.id == id)),
                            waveform_log_scale: self.waveform_log_scale,
                        }),
                        View::Connections => {
                            let selected_modulator = self.selected_modulator_id.and_then(|id| {
                                self.modulators.iter().find(|m| m.id == id).cloned()
                            });
                            connections::canvas_host::tracks(
                                self.state.clone(),
                                None,
                                selected_modulator,
                            )
                        }
                        View::AudioEditor => {
                            let play_disabled = (self.transport.playing && !self.transport.paused)
                                || self.transport.live_session_playing;
                            maolan_editor::app::embedded_view_with_play_disabled(
                                &self.audio_editor,
                                play_disabled,
                            )
                            .map(Message::AudioEditor)
                        }
                        View::X32 => mixosc::app::view(&self.hw_mixer).map(Message::HwMixer),
                        View::Session => {
                            let session_view_connections = {
                                let state = self.state.read().expect("state lock poisoned");
                                state.session_view_connections.clone()
                            };
                            let session_view: maolan_widgets::iced::Element<'_, Message> =
                                if let Some(ref track_name) = session_view_connections {
                                    let selected_modulator =
                                        self.selected_modulator_id.and_then(|id| {
                                            self.modulators.iter().find(|m| m.id == id).cloned()
                                        });
                                    let connections_view = connections::canvas_host::tracks(
                                        self.state.clone(),
                                        Some(track_name.clone()),
                                        selected_modulator,
                                    );
                                    let header = container(
                                        row![
                                            text(format!("Connections: {}", track_name))
                                                .size(12)
                                                .color(Color::WHITE),
                                            Space::new().width(Length::Fill),
                                            button("Plugin List")
                                                .on_press(Message::Show(Show::TrackPluginList)),
                                            button(text("×").size(12).color(Color::WHITE))
                                                .width(Length::Fixed(22.0))
                                                .height(Length::Fixed(22.0))
                                                .padding(0)
                                                .style(|theme: &Theme, _status| button::Style {
                                                    background: None,
                                                    text_color: theme.palette().text,
                                                    ..button::Style::default()
                                                })
                                                .on_press(Message::SessionViewConnectionsClose),
                                        ]
                                        .spacing(8)
                                        .align_y(Alignment::Center)
                                        .width(Length::Fill)
                                        .height(Length::Fill),
                                    )
                                    .width(Length::Fill)
                                    .height(Length::Fixed(32.0))
                                    .padding([0, 8])
                                    .style(|_theme| container::Style {
                                        background: Some(maolan_widgets::iced::Background::Color(
                                            Color::from_rgb(0.12, 0.12, 0.14),
                                        )),
                                        ..Default::default()
                                    });
                                    column![header, connections_view]
                                        .width(Length::Fill)
                                        .height(Length::Fill)
                                        .into()
                                } else {
                                    let state = self.state.read().expect("state lock poisoned");
                                    let hw_out_channels = state
                                        .hw_out
                                        .as_ref()
                                        .map(|hw| hw.channels)
                                        .unwrap_or(0)
                                        .max(1);
                                    let mut master_track = crate::state::Track::new(
                                        "Master".to_string(),
                                        state.hw_out_level,
                                        0,
                                        hw_out_channels,
                                        0,
                                        0,
                                    );
                                    master_track.balance = state.hw_out_balance;
                                    master_track.meter_out_db = state.hw_out_meter_db.clone();
                                    master_track.is_master = true;
                                    SessionView::view(crate::session_view::SessionViewInput {
                                        tracks: state.tracks.clone(),
                                        session: state.session.clone(),
                                        slot_runtimes: state.slot_runtimes.clone(),
                                        unused_audio_clips: state.unused_audio_clips.clone(),
                                        unused_midi_clips: state.unused_midi_clips.clone(),
                                        selected: state.selected.clone(),
                                        selected_scene: state.selected_scene,
                                        current_scene: state.current_scene,
                                        master_track: Some(master_track),
                                        session_scene_context_menu: state
                                            .session_scene_context_menu
                                            .clone(),
                                    })
                                };
                            let mixer_view = self.workspace.mixer_view(
                                self.mixer_level_edit_track.as_deref(),
                                &self.mixer_level_edit_input,
                                self.size.width,
                                self.ui.mixer_scroll_x,
                                self.ui.modulators_pane_visible,
                                self.selected_modulator_id
                                    .and_then(|id| self.modulators.iter().find(|m| m.id == id)),
                            );

                            let mixer_resize_hovered = self.ui.mixer_resize_hovered;
                            let mixer_resize_handle = mouse_area(
                                container("")
                                    .width(Length::Fill)
                                    .height(Length::Fixed(3.0))
                                    .style(move |_theme| container::Style {
                                        background: Some(maolan_widgets::iced::Background::Color(
                                            Color {
                                                r: 0.7,
                                                g: 0.7,
                                                b: 0.7,
                                                a: if mixer_resize_hovered { 0.95 } else { 0.6 },
                                            },
                                        )),
                                        ..Default::default()
                                    }),
                            )
                            .on_enter(Message::MixerResizeHover(true))
                            .on_exit(Message::MixerResizeHover(false))
                            .on_press(Message::MixerResizeStart);

                            container(
                                column![session_view, mixer_resize_handle, mixer_view]
                                    .width(Length::Fill)
                                    .height(Length::Fill),
                            )
                            .style(|_theme| crate::style::app_background())
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into()
                        }
                        View::JackConnections => connections::canvas_host::jack(self.state.clone()),
                        View::HwInputPorts => self.hw.jack_ports_view(true),
                        View::HwOutputPorts => self.hw.jack_ports_view(false),
                        View::TrackPlugins => {
                            connections::canvas_host::plugin_graph(self.state.clone())
                        }
                        View::Piano => self.workspace.piano_view(WorkspaceViewArgs {
                            session_root: None,
                            playhead_samples: Some(self.transport.transport_samples),
                            transport_active: self.transport.playing,
                            pixels_per_sample: self.pixels_per_sample(),
                            beat_pixels: self.beat_pixels(),
                            samples_per_bar: self.transport.samples_per_bar(&self.state),
                            loop_range_samples: None,
                            session_range_samples: None,
                            punch_range_samples: None,
                            snap_mode: self.timing.snap_mode,
                            samples_per_beat: self.transport.samples_per_beat(&self.state),
                            zoom_visible_bars: self.ui.zoom_visible_bars,
                            editor_scroll_x: self.ui.editor_scroll_x,
                            mixer_scroll_x: 0.0,
                            window_width: self.size.width,
                            window_height: self.size.height,
                            editor_scroll_y: self.ui.editor_scroll_y,
                            tracks_filter: "",
                            track_drag_active: false,
                            session_slot_drag_active: false,
                            tracks_resize_hovered: false,
                            mixer_resize_hovered: false,
                            tracks_visible: false,
                            editor_visible: false,
                            mixer_visible: false,
                            active_clip_drag: None,
                            active_clip_target_track: None,
                            active_clip_target_valid: false,
                            active_clip_snap_adjust_samples: 0.0,
                            active_clip_snap_targets: &[],
                            recording_preview_bounds: None,
                            recording_preview_peaks: None,
                            midi_clip_previews: None,
                            step_recording_active: self.transport.step_recording_active,
                            step_recording_cursor_samples: self
                                .transport
                                .step_recording_cursor_samples,
                            shift_pressed,
                            selected_tempo_points: self
                                .timing
                                .selected_tempo_points
                                .iter()
                                .copied()
                                .collect(),
                            selected_time_signature_points: self
                                .timing
                                .selected_time_signature_points
                                .iter()
                                .copied()
                                .collect(),
                            mixer_level_edit_track: None,
                            mixer_level_edit_input: "",
                            sample_rate: self.transport.playback_rate_hz,
                            modulators_pane_visible: self.ui.modulators_pane_visible,
                            selected_modulator: self
                                .selected_modulator_id
                                .and_then(|id| self.modulators.iter().find(|m| m.id == id)),
                            waveform_log_scale: self.waveform_log_scale,
                        }),
                        View::PitchCorrection => {
                            self.workspace.pitch_correction_view(WorkspaceViewArgs {
                                session_root: None,
                                playhead_samples: Some(self.transport.transport_samples),
                                transport_active: self.transport.playing,
                                pixels_per_sample: self.pixels_per_sample(),
                                beat_pixels: self.beat_pixels(),
                                samples_per_bar: self.transport.samples_per_bar(&self.state),
                                loop_range_samples: None,
                                session_range_samples: None,
                                punch_range_samples: None,
                                snap_mode: self.timing.snap_mode,
                                samples_per_beat: self.transport.samples_per_beat(&self.state),
                                zoom_visible_bars: self.ui.zoom_visible_bars,
                                editor_scroll_x: self.ui.editor_scroll_x,
                                mixer_scroll_x: 0.0,
                                window_width: self.size.width,
                                window_height: self.size.height,
                                editor_scroll_y: self.ui.editor_scroll_y,
                                tracks_filter: "",
                                track_drag_active: false,
                                session_slot_drag_active: false,
                                tracks_resize_hovered: false,
                                mixer_resize_hovered: false,
                                tracks_visible: false,
                                editor_visible: false,
                                mixer_visible: false,
                                active_clip_drag: None,
                                active_clip_target_track: None,
                                active_clip_target_valid: false,
                                active_clip_snap_adjust_samples: 0.0,
                                active_clip_snap_targets: &[],
                                recording_preview_bounds: None,
                                recording_preview_peaks: None,
                                midi_clip_previews: None,
                                step_recording_active: false,
                                step_recording_cursor_samples: 0,
                                shift_pressed,
                                selected_tempo_points: self
                                    .timing
                                    .selected_tempo_points
                                    .iter()
                                    .copied()
                                    .collect(),
                                selected_time_signature_points: self
                                    .timing
                                    .selected_time_signature_points
                                    .iter()
                                    .copied()
                                    .collect(),
                                mixer_level_edit_track: None,
                                mixer_level_edit_input: "",
                                sample_rate: self.transport.playback_rate_hz,
                                modulators_pane_visible: self.ui.modulators_pane_visible,
                                selected_modulator: self
                                    .selected_modulator_id
                                    .and_then(|id| self.modulators.iter().find(|m| m.id == id)),
                                waveform_log_scale: self.waveform_log_scale,
                            })
                        }
                    };

                    let menu_state = {
                        let state = self.state.read().expect("state lock poisoned");
                        MenuViewState {
                            has_selected_track: !state.selected.is_empty(),
                            selected_tracks: state.selected.clone(),
                            viewing_track_connections: state
                                .plugin_graph_clip
                                .is_none()
                                .then(|| state.plugin_graph_track.clone())
                                .flatten(),
                            tracks_visible: self.ui.tracks_visible,
                            editor_visible: self.ui.editor_visible,
                            mixer_visible: self.ui.mixer_visible,
                            toolbar_visible: self.ui.toolbar_visible,
                            log_visible: self.ui.show_log_window,
                            shortcuts_pane_visible: self.ui.shortcuts_pane_visible,
                            modulators_pane_visible: self.ui.modulators_pane_visible,
                            clips_pane_visible: self.ui.clips_pane_visible,
                            iodelay_enabled: state
                                .iodelay_section
                                .get("enabled")
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false),
                            waveform_log_scale: self.waveform_log_scale,
                            active_view: state.view.clone(),
                        }
                    };
                    let mut content = column![self.menu.view(menu_state),];
                    if self.ui.toolbar_visible && !matches!(view_kind, View::AudioEditor) {
                        content = content.push(self.toolbar.view(ToolbarViewState {
                            playing: self.transport.playing,
                            paused: self.transport.paused,
                            live_session_playing: matches!(view_kind, View::Session)
                                && self.transport.live_session_playing,
                            recording: self.transport.record_armed,
                            metronome_enabled: self.transport.metronome_enabled,
                            has_session_end,
                            has_loop_range: self.transport.loop_range_samples.is_some(),
                            loop_enabled: self.transport.loop_enabled,
                            has_punch_range: self.transport.punch_range_samples.is_some(),
                            punch_enabled: self.transport.punch_enabled,
                            snap_mode: self.timing.snap_mode,
                            midi_editor_active: matches!(
                                view_kind,
                                View::Piano | View::PitchCorrection
                            ),
                            midi_snap_mode: self.timing.midi_snap_mode,
                            step_recording_active: self.transport.step_recording_active,
                            tempo_input: self.timing.tempo_input.clone(),
                            follows_midi_clock: self.prefs_midi_clock_master == Some(false),
                            tsig_num_input: self.timing.time_signature_num_input.clone(),
                            tsig_denom_input: self.timing.time_signature_denom_input.clone(),
                            playhead_time_label,
                            playhead_bar,
                            playhead_beat,
                            active_view: Some(view_kind.clone()),
                            connections_zoom_visible: matches!(
                                view_kind,
                                View::Connections | View::TrackPlugins
                            ) || (matches!(view_kind, View::Session)
                                && session_view_connections_active)
                                || (matches!(view_kind, View::Workspace)
                                    && editor_connections_active),
                        }));
                    }
                    if matches!(view_kind, View::TrackPlugins) {
                        let header = clip_header.unwrap_or_else(|| "Track Plugins".to_string());
                        content = content.push(
                            container(
                                row![
                                    text(header),
                                    button("Plugin List")
                                        .on_press(Message::Show(Show::TrackPluginList))
                                ]
                                .spacing(8),
                            )
                            .padding(8),
                        );
                    }
                    if matches!(view_kind, View::Connections)
                        && let Some(ref folder_name) = connections_folder
                    {
                        content = content.push(
                            container(
                                row![
                                    text(format!("Folder: {}", folder_name)),
                                    button("Plugin List")
                                        .on_press(Message::Show(Show::TrackPluginList))
                                ]
                                .spacing(8),
                            )
                            .padding(8),
                        );
                    }
                    let has_timing_selection = !self.timing.selected_tempo_points.is_empty()
                        || !self.timing.selected_time_signature_points.is_empty();
                    let mut view: maolan_widgets::iced::Element<'_, Message> = if matches!(
                        view_kind,
                        View::Workspace | View::Piano | View::PitchCorrection
                    )
                        && has_timing_selection
                    {
                        let lane_label = match self.timing.timing_selection_lane {
                            Some(super::TimingSelectionLane::Tempo) => "Tempo Points",
                            Some(super::TimingSelectionLane::TimeSignature) => {
                                "Time Signature Points"
                            }
                            None => "Timing Points",
                        };
                        let selected_count = if !self.timing.selected_tempo_points.is_empty() {
                            self.timing.selected_tempo_points.len()
                        } else {
                            self.timing.selected_time_signature_points.len()
                        };
                        let editor_panel = container(
                            column![
                                text(lane_label),
                                text(format!("{selected_count} selected")).size(11),
                                text_input("BPM", &self.timing.tempo_input)
                                    .on_input(Message::TempoInputChanged)
                                    .on_submit(Message::TempoInputCommit),
                                row![
                                    text_input("Num", &self.timing.time_signature_num_input)
                                        .on_input(Message::TimeSignatureNumeratorInputChanged)
                                        .on_submit(Message::TimeSignatureInputCommit)
                                        .width(Length::Fill),
                                    text_input("Den", &self.timing.time_signature_denom_input)
                                        .on_input(Message::TimeSignatureDenominatorInputChanged)
                                        .on_submit(Message::TimeSignatureInputCommit)
                                        .width(Length::Fill),
                                ]
                                .spacing(6),
                                row![
                                    button("Duplicate").on_press(
                                        if !self.timing.selected_tempo_points.is_empty() {
                                            Message::TempoSelectionDuplicate
                                        } else {
                                            Message::TimeSignatureSelectionDuplicate
                                        }
                                    ),
                                    button("Reset").on_press(
                                        if !self.timing.selected_tempo_points.is_empty() {
                                            Message::TempoSelectionResetToPrevious
                                        } else {
                                            Message::TimeSignatureSelectionResetToPrevious
                                        }
                                    ),
                                ]
                                .spacing(6),
                                row![
                                    button("Delete").on_press(
                                        if !self.timing.selected_tempo_points.is_empty() {
                                            Message::TempoSelectionDelete
                                        } else {
                                            Message::TimeSignatureSelectionDelete
                                        }
                                    ),
                                    button("Clear").on_press(Message::ClearTimingPointSelection),
                                ]
                                .spacing(6),
                            ]
                            .spacing(8),
                        )
                        .style(|_theme| container::Style {
                            border: Border {
                                color: Color::from_rgba(0.34, 0.42, 0.56, 0.72),
                                width: 1.0,
                                ..Border::default()
                            },
                            ..crate::style::app_background()
                        })
                        .width(Length::Fixed(220.0))
                        .height(Length::Fill)
                        .padding(8);
                        row![container(view).width(Length::Fill), editor_panel]
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into()
                    } else {
                        view
                    };
                    if self.ui.midi_mappings_panel_open {
                        let mappings_list = if self.ui.midi_mappings_report_lines.is_empty() {
                            column![text("No MIDI mappings loaded").size(11)]
                        } else {
                            self.ui
                                .midi_mappings_report_lines
                                .iter()
                                .fold(column![].spacing(4), |col, line| {
                                    col.push(text(line.clone()).size(11))
                                })
                        };
                        let mappings_panel = container(
                            column![
                                row![
                                    text("MIDI Mappings"),
                                    button("Refresh")
                                        .on_press(Message::MidiLearnMappingsReportRequest),
                                    button("Clear All")
                                        .on_press(Message::MidiLearnMappingsClearAllRequest),
                                    button("Hide").on_press(Message::MidiLearnMappingsPanelToggle),
                                ]
                                .spacing(6),
                                scrollable(mappings_list).height(Length::Fill),
                            ]
                            .spacing(8),
                        )
                        .style(|_theme| container::Style {
                            border: Border {
                                color: Color::from_rgba(0.34, 0.42, 0.56, 0.72),
                                width: 1.0,
                                ..Border::default()
                            },
                            ..crate::style::app_background()
                        })
                        .width(Length::Fixed(340.0))
                        .height(Length::Fill)
                        .padding(8);
                        view = row![container(view).width(Length::Fill), mappings_panel]
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into();
                    }
                    if matches!(self.modal, Some(Show::AddTrack | Show::AddFolder)) {
                        view = row![container(view).width(Length::Fill), self.add_track.view()]
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into();
                    }
                    if matches!(self.modal, Some(Show::GenerateAudio)) {
                        view = row![
                            container(view).width(Length::Fill),
                            self.generate_audio_view()
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    if matches!(self.modal, Some(Show::GenerateMidi)) {
                        view = row![
                            container(view).width(Length::Fill),
                            self.generate_midi_view()
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    if show_marker_dialog {
                        view = row![
                            container(view).width(Length::Fill),
                            self.track_marker.view()
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    if self.ui.shortcuts_pane_visible {
                        view = row![
                            container(view).width(Length::Fill),
                            crate::shortcuts_pane::ShortcutsPane::view(
                                view_kind,
                                shortcuts_hint.as_deref(),
                                &self.shortcut_overrides,
                                self.ui.shortcut_capture_action,
                            )
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    if self.ui.modulators_pane_visible {
                        view = row![
                            container(view).width(Length::Fill),
                            crate::modulators_pane::ModulatorsPane::view(
                                &self.modulators,
                                self.selected_modulator_id,
                            )
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    if let Some(clips_pane) = clips_pane {
                        view = row![container(view).width(Length::Fill), clips_pane]
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .into();
                    }
                    if self.clip_groove.is_open() {
                        view = row![
                            container(view).width(Length::Fill),
                            self.clip_groove.view(self.session_dir.as_deref())
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into();
                    }
                    content = content.push(view);
                    if self.transfer.import_in_progress {
                        let overall_progress = if self.transfer.import_total_files > 0 {
                            (self.transfer.import_current_file as f32 - 1.0
                                + self.transfer.import_file_progress)
                                / self.transfer.import_total_files as f32
                        } else {
                            0.0
                        }
                        .clamp(0.0, 1.0);

                        let operation_text =
                            if let Some(ref op) = self.transfer.import_current_operation {
                                format!(" [{}]", op)
                            } else {
                                String::new()
                            };

                        content = content.push(
                            container(
                                column![
                                    text(format!(
                                        "Importing file {}/{}{}{}",
                                        self.transfer.import_current_file,
                                        self.transfer.import_total_files,
                                        operation_text,
                                        if self.transfer.import_current_filename.is_empty() {
                                            String::new()
                                        } else {
                                            format!(": {}", self.transfer.import_current_filename)
                                        }
                                    )),
                                    row![
                                        text("File:"),
                                        progress_bar(0.0..=1.0, self.transfer.import_file_progress),
                                        text(format!(
                                            "{:.0}%",
                                            self.transfer.import_file_progress * 100.0
                                        ))
                                    ]
                                    .spacing(8)
                                    .align_y(maolan_widgets::iced::Alignment::Center),
                                    row![
                                        text("Total:"),
                                        progress_bar(0.0..=1.0, overall_progress),
                                        text(format!("{:.0}%", overall_progress * 100.0))
                                    ]
                                    .spacing(8)
                                    .align_y(maolan_widgets::iced::Alignment::Center),
                                ]
                                .spacing(8),
                            )
                            .width(Length::Fill)
                            .padding(8),
                        );
                    }
                    if self.generate.clip_pitch_correction_in_progress {
                        let operation_text =
                            if let Some(ref op) = self.generate.clip_pitch_correction_operation {
                                format!(" [{}]", op)
                            } else {
                                String::new()
                            };
                        content = content.push(
                            container(
                                column![
                                    text(format!(
                                        "Running pitch detection{}{}",
                                        operation_text,
                                        if self.generate.clip_pitch_correction_clip_name.is_empty()
                                        {
                                            String::new()
                                        } else {
                                            format!(
                                                ": {}",
                                                self.generate.clip_pitch_correction_clip_name
                                            )
                                        }
                                    )),
                                    row![
                                        text("Progress:"),
                                        progress_bar(
                                            0.0..=1.0,
                                            self.generate.clip_pitch_correction_progress
                                        ),
                                        text(format!(
                                            "{:.0}%",
                                            self.generate.clip_pitch_correction_progress * 100.0
                                        ))
                                    ]
                                    .spacing(8)
                                    .align_y(maolan_widgets::iced::Alignment::Center),
                                ]
                                .spacing(8),
                            )
                            .width(Length::Fill)
                            .padding(8),
                        );
                    }
                    let status_bar = container(last_message_status_text(
                        &self.ui.status_message_cache.borrow(),
                    ))
                    .width(Length::Fill)
                    .padding(8);
                    self.wrap_with_log_window(
                        column![
                            container(content).width(Length::Fill).height(Length::Fill),
                            status_bar,
                        ]
                        .width(Length::Fill)
                        .height(Length::Fill)
                        .into(),
                    )
                }
            }
        } else {
            let message = state.message.clone();
            drop(state);
            self.wrap_with_log_window(
                column![
                    container(self.hw.audio_view())
                        .width(Length::Fill)
                        .height(Length::Fill),
                    container(last_message_status_text(&message))
                        .width(Length::Fill)
                        .padding(8),
                ]
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtc_bar_conversion_uses_saved_tempo_only_until_clock_tempo_exists() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tempo = 300.0;
            state.tempo_points = vec![crate::state::TempoPoint {
                sample: 0,
                bpm: 300.0,
            }];
        }

        {
            let state = app.state.read().expect("state lock poisoned");
            assert_eq!(app.playhead_bar_beat(&state, 96_000), (2, 3));
        }
        app.transport.external_tempo_bpm = Some(120.0);
        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(app.playhead_bar_beat(&state, 96_000), (1, 1));
    }

    #[test]
    fn external_clock_tempo_drives_timeline_and_playhead_bars() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tempo = 300.0;
            state.tempo_points = vec![crate::state::TempoPoint {
                sample: 0,
                bpm: 300.0,
            }];
        }
        app.transport.external_tempo_bpm = Some(120.0);
        app.transport.timeline_scale_bpm = Some(120.0);

        assert_eq!(app.transport.samples_per_bar(&app.state), 96_000.0);
        app.transport.external_tempo_bpm = Some(121.0);
        assert_eq!(app.transport.samples_per_bar(&app.state), 96_000.0);
        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(app.playhead_bar_beat(&state, 288_000), (3, 1));
        assert_eq!(state.tempo_points[0].bpm, 300.0);
    }
}
