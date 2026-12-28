mod context_menu;
mod cursor_override;
mod drag_preview;
mod editor;
mod mixer;
mod ruler;
mod tempo;
mod tracks;

use crate::{
    connections,
    consts::{
        state_ids::METRONOME_TRACK_ID,
        widget_piano::{
            KEYBOARD_WIDTH, MAIN_SPLIT_SPACING, RIGHT_SCROLL_GUTTER_WIDTH, TOOLS_STRIP_WIDTH,
        },
        workspace::{
            MIN_TIMELINE_BARS, PLAYHEAD_WIDTH_PX, TIMELINE_LEFT_INSET_PX, TRACK_SEARCH_HEIGHT,
        },
    },
    message::{DraggedClip, Message, Show, SnapMode},
    state::{MidiClipPreviewMap, State},
    view_api,
    widget::{midi_edit, pitch_correction},
};
use cursor_override::CursorOverride;
pub(crate) use editor::editor_track_rows;
use editor::{EditorViewArgs, OwnedEditorViewArgs};
use maolan_widgets::iced::{
    Alignment, Background, Color, Element, Length, Point, Rectangle, Renderer, Theme,
    advanced::mouse,
    widget::{
        Id, Space, Stack, button, canvas, column, container, lazy, mouse_area, pin, row,
        scrollable, text,
    },
};
use maolan_widgets::iced_drop::droppable;
use maolan_widgets::{
    horizontal_scrollbar::HorizontalScrollbar, vertical_scrollbar::VerticalScrollbar,
};
use ruler::RulerViewArgs;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};
use tempo::{TempoViewArgs, TimelineZoomTarget};

fn workspace_drop_target(
    content: Element<'_, Message>,
    track_drag_active: bool,
    session_slot_drag_active: bool,
) -> Element<'_, Message> {
    // Inserting this wrapper only when dragging replaces the widget tree,
    // discarding the gesture state of the track that just started dragging.
    let workspace = droppable(content);
    if track_drag_active {
        workspace.on_drop(Message::TrackDropped).into()
    } else if session_slot_drag_active {
        workspace
            .on_drop(|_point, _rect| Message::WorkspaceSessionSlotDropped)
            .into()
    } else {
        workspace.into()
    }
}

pub use crate::consts::workspace_ids::{
    EDITOR_SCROLL_ID, EDITOR_TIMELINE_SCROLL_ID, PIANO_RULER_SCROLL_ID, PIANO_TEMPO_SCROLL_ID,
    TRACKS_SCROLL_ID, WORKSPACE_RULER_SCROLL_ID, WORKSPACE_TEMPO_SCROLL_ID,
};

pub(crate) fn timeline_sample_to_x_f32(sample: f32, pixels_per_sample: f32, inset_px: f32) -> f32 {
    inset_px + (sample * pixels_per_sample).max(0.0)
}

pub(crate) fn timeline_sample_to_x(sample: usize, pixels_per_sample: f32, inset_px: f32) -> f32 {
    timeline_sample_to_x_f32(sample as f32, pixels_per_sample, inset_px)
}

pub(crate) fn timeline_x_to_sample_f32(x: f32, pixels_per_sample: f32, inset_px: f32) -> f32 {
    if pixels_per_sample <= 1.0e-9 {
        0.0
    } else {
        ((x - inset_px).max(0.0) / pixels_per_sample).max(0.0)
    }
}

fn clip_playhead_x(
    playhead_samples: Option<f64>,
    clip_start_samples: usize,
    pixels_per_sample: f32,
) -> Option<f32> {
    playhead_samples
        .map(|sample| ((sample as f32 - clip_start_samples as f32) * pixels_per_sample).max(0.0))
}

/// Shared horizontal-scroll conversion between the app's scroll state
/// (timeline samples) and the absolute content offset applied to every
/// synced scrollable (editor timeline, ruler, tempo). All of them render
/// the same content coordinates, so one conversion serves all; each
/// scrollable clamps the offset to its own viewport.
pub(crate) fn timeline_scroll_offset_px(origin_samples: f32, pixels_per_sample: f32) -> f32 {
    (origin_samples.max(0.0) * pixels_per_sample.max(0.0)).max(0.0)
}

pub(crate) fn timeline_scroll_origin_samples(offset_px: f32, pixels_per_sample: f32) -> f32 {
    if pixels_per_sample <= 1.0e-9 {
        0.0
    } else {
        (offset_px.max(0.0) / pixels_per_sample).max(0.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct ClipSnapEdge {
    pub clip_id: crate::state::ClipId,
    pub sample: usize,
}

pub(crate) fn snap_range_samples(
    start_x: f32,
    end_x: f32,
    pixels_per_sample: f32,
    timeline_left_inset_px: f32,
    snap_mode: SnapMode,
    samples_per_beat: f32,
    samples_per_bar: f32,
    clip_snap_edges: &[ClipSnapEdge],
) -> (usize, usize) {
    let snap_interval = match snap_mode {
        SnapMode::NoSnap | SnapMode::Clips => 1.0,
        SnapMode::Bar => samples_per_bar.max(1.0),
        SnapMode::BarHalf => (samples_per_bar / 2.0).max(1.0),
        SnapMode::Beat => samples_per_beat.max(1.0),
        SnapMode::Eighth => (samples_per_beat / 2.0).max(1.0),
        SnapMode::Sixteenth => (samples_per_beat / 4.0).max(1.0),
        SnapMode::ThirtySecond => (samples_per_beat / 8.0).max(1.0),
        SnapMode::SixtyFourth => (samples_per_beat / 16.0).max(1.0),
    };
    let range_start_x = start_x.min(end_x).max(0.0);
    let range_end_x = start_x.max(end_x).max(0.0);
    let sample_at_x = |x: f32| {
        timeline_x_to_sample_f32(x, pixels_per_sample, timeline_left_inset_px)
            .round()
            .max(0.0) as usize
    };
    let snap_clip = |sample: usize| {
        let threshold_samples = (12.0 / pixels_per_sample.max(1.0e-6)).max(1.0);
        clip_snap_edges
            .iter()
            .map(|edge| (sample.abs_diff(edge.sample), edge.sample))
            .filter(|(distance, _)| (*distance as f32) <= threshold_samples)
            .min_by_key(|(distance, edge_sample)| (*distance, *edge_sample))
            .map(|(_, edge_sample)| edge_sample)
            .unwrap_or(sample)
    };
    let snap_x = |x: f32| {
        if matches!(snap_mode, SnapMode::Clips) {
            snap_clip(sample_at_x(x)) as f32
        } else if matches!(snap_mode, SnapMode::NoSnap) {
            (x / pixels_per_sample).max(0.0)
        } else {
            ((x / pixels_per_sample) / snap_interval).round() * snap_interval
        }
    };
    let start_sample = snap_x(range_start_x);
    let mut end_sample = snap_x(range_end_x);
    if end_sample <= start_sample {
        end_sample = start_sample + snap_interval;
    }
    (start_sample as usize, end_sample as usize)
}

#[derive(Debug, Clone, Copy)]
pub(super) struct VisibleTrackWindow {
    pub start_index: usize,
    pub end_index: usize,
    pub top_padding: f32,
    pub bottom_padding: f32,
}

fn compute_visible_track_window(
    track_heights: &[f32],
    scroll_y: f32,
    viewport_height: f32,
) -> VisibleTrackWindow {
    compute_visible_track_window_with_overscan(track_heights, scroll_y, viewport_height, 240.0)
}

fn compute_visible_track_window_with_overscan(
    track_heights: &[f32],
    scroll_y: f32,
    viewport_height: f32,
    overscan_px: f32,
) -> VisibleTrackWindow {
    if track_heights.is_empty() {
        return VisibleTrackWindow {
            start_index: 0,
            end_index: 0,
            top_padding: 0.0,
            bottom_padding: 0.0,
        };
    }

    let total_height = track_heights.iter().sum::<f32>().max(1.0);
    let viewport_height = viewport_height.max(track_heights[0]).min(total_height);
    let max_scroll = (total_height - viewport_height).max(0.0);
    let scroll_top = scroll_y.clamp(0.0, 1.0) * max_scroll;
    let visible_top = (scroll_top - overscan_px).max(0.0);
    let visible_bottom = (scroll_top + viewport_height + overscan_px).min(total_height);

    let mut top_padding = 0.0;
    let mut start_index = 0;
    while start_index < track_heights.len()
        && top_padding + track_heights[start_index] <= visible_top
    {
        top_padding += track_heights[start_index];
        start_index += 1;
    }

    let mut bottom_edge = top_padding;
    let mut end_index = start_index;
    while end_index < track_heights.len() && bottom_edge < visible_bottom {
        bottom_edge += track_heights[end_index];
        end_index += 1;
    }

    if start_index == end_index {
        end_index = (start_index + 1).min(track_heights.len());
        bottom_edge = top_padding + track_heights[start_index.min(track_heights.len() - 1)];
    }

    VisibleTrackWindow {
        start_index,
        end_index,
        top_padding,
        bottom_padding: (total_height - bottom_edge).max(0.0),
    }
}

pub struct Workspace {
    state: State,
    editor: editor::Editor,
    mixer: mixer::Mixer,
    midi_edit: midi_edit::MIDIEdit<crate::widget::AppStateHandle>,
    pitch_correction: pitch_correction::PitchCorrection<crate::widget::AppStateHandle>,
    ruler: ruler::Ruler,
    tempo: tempo::Tempo,
    tracks: tracks::Tracks,
    /// Real height of the editor lanes viewport as f32 bits, recorded every
    /// frame by the probe overlay; 0 until the first frame is drawn.
    editor_viewport_height_px: Arc<AtomicU32>,
}

/// Invisible overlay that measures the editor lanes viewport: its bounds are
/// exactly the area the track scrollable occupies, which cannot be derived
/// from the window size because the menu/toolbar/status-bar heights vary.
#[derive(Clone)]
struct ViewportProbeCanvas {
    height_bits: Arc<AtomicU32>,
}

impl canvas::Program<Message> for ViewportProbeCanvas {
    type State = ();

    fn update(
        &self,
        _state: &mut Self::State,
        _event: &maolan_widgets::iced::Event,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if bounds.height.is_finite() && bounds.height > 0.0 {
            let previous = self
                .height_bits
                .swap(bounds.height.to_bits(), Ordering::Relaxed);
            if previous != bounds.height.to_bits() {
                return Some(canvas::Action::publish(Message::None));
            }
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        _renderer: &Renderer,
        _theme: &Theme,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![]
    }
}

pub struct WorkspaceViewArgs<'a> {
    pub session_root: Option<&'a PathBuf>,
    pub playhead_samples: Option<f64>,
    pub transport_active: bool,
    pub pixels_per_sample: f32,
    pub beat_pixels: f32,
    pub samples_per_bar: f32,
    pub loop_range_samples: Option<(usize, usize)>,
    pub session_range_samples: Option<(usize, usize)>,
    pub punch_range_samples: Option<(usize, usize)>,
    pub snap_mode: SnapMode,
    pub samples_per_beat: f32,
    pub zoom_visible_bars: f32,
    pub editor_scroll_x: f32,
    pub mixer_scroll_x: f32,
    pub window_width: f32,
    pub window_height: f32,
    pub editor_scroll_y: f32,
    pub tracks_filter: &'a str,
    pub track_drag_active: bool,
    pub session_slot_drag_active: bool,
    pub tracks_resize_hovered: bool,
    pub mixer_resize_hovered: bool,
    pub tracks_visible: bool,
    pub editor_visible: bool,
    pub mixer_visible: bool,
    pub active_clip_drag: Option<&'a DraggedClip>,
    pub active_clip_target_track: Option<&'a str>,
    pub active_clip_target_valid: bool,
    pub active_clip_snap_adjust_samples: f32,
    pub active_clip_snap_targets: &'a [crate::state::ClipId],
    pub recording_preview_bounds: Option<(usize, usize)>,
    pub recording_preview_peaks:
        Option<&'a HashMap<String, maolan_engine::message::RecordingPeakPreview>>,
    pub midi_clip_previews: Option<&'a MidiClipPreviewMap>,
    pub step_recording_active: bool,
    pub step_recording_cursor_samples: usize,
    pub shift_pressed: bool,
    pub selected_tempo_points: Vec<usize>,
    pub selected_time_signature_points: Vec<usize>,
    pub mixer_level_edit_track: Option<&'a str>,
    pub mixer_level_edit_input: &'a str,
    pub sample_rate: f64,
    pub modulators_pane_visible: bool,
    pub selected_modulator: Option<&'a crate::state::Modulator>,
    pub waveform_log_scale: bool,
}

impl Workspace {
    pub fn new(state: State) -> Self {
        Self {
            state: state.clone(),
            editor: editor::Editor::new(state.clone()),
            mixer: mixer::Mixer::new(state.clone()),
            midi_edit: midi_edit::MIDIEdit::new(crate::widget::AppStateHandle(state.clone())),
            pitch_correction: pitch_correction::PitchCorrection::new(
                crate::widget::AppStateHandle(state.clone()),
            ),
            ruler: ruler::Ruler::new(),
            tempo: tempo::Tempo::new(),
            tracks: tracks::Tracks::new(state.clone()),
            editor_viewport_height_px: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn update(&mut self, _message: &Message) {}

    pub fn set_midi_edit_midnam_note_names(
        &mut self,
        names: &std::collections::HashMap<u8, String>,
    ) {
        self.midi_edit.set_midnam_note_names(names);
    }

    fn collect_clip_snap_edges(&self) -> Vec<ClipSnapEdge> {
        let state = self.state.read().expect("state lock poisoned");
        let mut edges = Vec::new();
        for track in &state.tracks {
            for (clip_idx, clip) in track.audio.clips.iter().enumerate() {
                let clip_id = crate::state::ClipId {
                    track_idx: track.name.clone(),
                    clip_idx,
                    kind: crate::state::Kind::Audio,
                };
                edges.push(ClipSnapEdge {
                    clip_id: clip_id.clone(),
                    sample: clip.start,
                });
                edges.push(ClipSnapEdge {
                    clip_id,
                    sample: clip.start.saturating_add(clip.length),
                });
            }
            for (clip_idx, clip) in track.midi.clips.iter().enumerate() {
                let clip_id = crate::state::ClipId {
                    track_idx: track.name.clone(),
                    clip_idx,
                    kind: crate::state::Kind::MIDI,
                };
                edges.push(ClipSnapEdge {
                    clip_id: clip_id.clone(),
                    sample: clip.start,
                });
                edges.push(ClipSnapEdge {
                    clip_id,
                    sample: clip.start.saturating_add(clip.length),
                });
            }
        }
        edges.sort_unstable_by(|a, b| {
            a.sample
                .cmp(&b.sample)
                .then_with(|| a.clip_id.track_idx.cmp(&b.clip_id.track_idx))
                .then_with(|| a.clip_id.clip_idx.cmp(&b.clip_id.clip_idx))
                .then_with(|| {
                    view_api::clip_kind_key(a.clip_id.kind)
                        .cmp(&view_api::clip_kind_key(b.clip_id.kind))
                })
        });
        edges.dedup();
        edges
    }

    fn playhead_line() -> Element<'static, Message> {
        container("")
            .width(Length::Fixed(PLAYHEAD_WIDTH_PX))
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color {
                    r: 0.95,
                    g: 0.18,
                    b: 0.14,
                    a: 0.95,
                })),
                ..container::Style::default()
            })
            .into()
    }

    pub fn view<'a>(&'a self, args: WorkspaceViewArgs<'a>) -> Element<'a, Message> {
        let WorkspaceViewArgs {
            session_root,
            playhead_samples,
            transport_active,
            pixels_per_sample,
            beat_pixels,
            samples_per_bar,
            loop_range_samples,
            session_range_samples,
            punch_range_samples,
            snap_mode,
            samples_per_beat,
            zoom_visible_bars,
            editor_scroll_x,
            mixer_scroll_x,
            window_width,
            window_height,
            editor_scroll_y,
            tracks_filter,
            track_drag_active,
            session_slot_drag_active,
            tracks_resize_hovered,
            mixer_resize_hovered,
            tracks_visible,
            editor_visible,
            mixer_visible,
            active_clip_drag,
            active_clip_target_track,
            active_clip_target_valid,
            active_clip_snap_adjust_samples,
            active_clip_snap_targets,
            recording_preview_bounds,
            recording_preview_peaks,
            midi_clip_previews,
            step_recording_active: _,
            step_recording_cursor_samples: _,
            shift_pressed,
            selected_tempo_points,
            selected_time_signature_points,
            mixer_level_edit_track,
            mixer_level_edit_input,
            sample_rate,
            modulators_pane_visible,
            selected_modulator,
            waveform_log_scale,
        } = args;
        let (
            tracks_width,
            tracks_width_px,
            max_end_samples,
            tracks_total_height,
            track_heights,
            tempo,
            time_signature,
            tempo_points,
            time_signature_points,
            mixer_height_px,
            markers,
            editor_connections,
        ) = {
            let state = self.state.read().expect("state lock poisoned");
            let max_end_samples = state
                .tracks
                .iter()
                .map(|track| {
                    let audio_max = track
                        .audio
                        .clips
                        .iter()
                        .map(|clip| clip.start.saturating_add(clip.length))
                        .max()
                        .unwrap_or(0);
                    let midi_max = track
                        .midi
                        .clips
                        .iter()
                        .map(|clip| clip.start.saturating_add(clip.length))
                        .max()
                        .unwrap_or(0);
                    audio_max.max(midi_max)
                })
                .max()
                .unwrap_or(0);
            let track_heights = state
                .tracks
                .iter()
                .filter(|track| {
                    track.name != METRONOME_TRACK_ID
                        && track.parent_track.is_none()
                        && !track.is_inside_closed_folder(&state.tracks)
                })
                .map(|track| track.visible_height(&state.tracks))
                .collect::<Vec<_>>();
            let markers = state
                .session_markers
                .iter()
                .map(|m| (m.sample, m.name.clone()))
                .collect::<Vec<_>>();
            (
                state.tracks_width,
                match state.tracks_width {
                    Length::Fixed(width) => width,
                    _ => 200.0,
                },
                max_end_samples,
                track_heights.iter().sum::<f32>().max(1.0),
                track_heights,
                state.tempo,
                (state.time_signature_num, state.time_signature_denom),
                state
                    .tempo_points
                    .iter()
                    .map(|p| (p.sample, p.bpm))
                    .collect::<Vec<_>>(),
                state
                    .time_signature_points
                    .iter()
                    .map(|p| (p.sample, p.numerator, p.denominator))
                    .collect::<Vec<_>>(),
                match state.mixer_height {
                    Length::Fixed(height) => height,
                    _ => 300.0,
                },
                markers,
                state.editor_connections.clone(),
            )
        };
        const TOP_CHROME_ESTIMATE_PX: f32 = 72.0;
        const MIXER_SPLITTER_HEIGHT_PX: f32 = 3.0;
        let track_viewport_height = (window_height
            - TOP_CHROME_ESTIMATE_PX
            - if mixer_visible {
                mixer_height_px + MIXER_SPLITTER_HEIGHT_PX
            } else {
                0.0
            }
            - self.tempo.height()
            - TRACK_SEARCH_HEIGHT
            - self.ruler.height())
        .max(160.0);
        let visible_track_window =
            compute_visible_track_window(&track_heights, editor_scroll_y, track_viewport_height);
        // The session-overview border must reflect exactly the tracks in the
        // viewport: no render overscan, and the measured viewport height
        // recorded by the probe overlay instead of the window-size estimate.
        let measured_viewport_height = {
            let height = f32::from_bits(self.editor_viewport_height_px.load(Ordering::Relaxed));
            if height.is_finite() && height > 0.0 {
                Some(height)
            } else {
                None
            }
        };
        let min_visible_samples = (samples_per_bar * zoom_visible_bars).max(1.0) as usize;
        let min_timeline_samples = (samples_per_bar * MIN_TIMELINE_BARS).max(1.0) as usize;
        let right_padding_samples = ((samples_per_bar * zoom_visible_bars) * 0.5).max(1.0) as usize;
        let playhead_extent_samples = playhead_samples
            .map(|sample| sample.max(0.0) as usize)
            .unwrap_or(0)
            .saturating_add(right_padding_samples);
        let content_extent_samples = max_end_samples.saturating_add(right_padding_samples);
        let timeline_samples = max_end_samples
            .max(playhead_extent_samples)
            .max(content_extent_samples)
            .max(min_visible_samples)
            .max(min_timeline_samples);
        let editor_content_width = (timeline_samples as f32 * pixels_per_sample).max(1.0);
        let workspace_content_height =
            TRACK_SEARCH_HEIGHT + self.tempo.height() + self.ruler.height() + tracks_total_height;
        let track_context_menu_overlay = {
            let state = self.state.read().expect("state lock poisoned");
            tracks::track_context_menu_overlay(
                &state,
                track_viewport_height - 36.0,
                selected_modulator,
            )
        };
        let clip_context_menu_overlay = {
            let state = self.state.read().expect("state lock poisoned");
            editor::clip_context_menu_overlay(&state, transport_active)
        };
        let tracks_scrolled = scrollable(self.tracks.view(
            visible_track_window,
            selected_modulator,
            tracks_filter,
        ))
        .id(Id::new(TRACKS_SCROLL_ID))
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::hidden(),
        ))
        .on_scroll(|viewport| Message::EditorScrollYChanged(viewport.relative_offset().y))
        .width(tracks_width)
        .height(Length::Fill);

        let right_panel: Element<'_, Message> = if editor_visible {
            let playhead_x_timeline = playhead_samples.map(|sample| {
                timeline_sample_to_x_f32(sample as f32, pixels_per_sample, TIMELINE_LEFT_INSET_PX)
            });
            let clip_snap_edges = self.collect_clip_snap_edges();

            let editor_render_hash = self.editor.render_hash(&EditorViewArgs {
                session_root,
                pixels_per_sample,
                samples_per_bar,
                snap_mode,
                samples_per_beat,
                active_clip_drag,
                active_target_track: active_clip_target_track,
                active_target_valid: active_clip_target_valid,
                active_clip_snap_adjust_samples,
                active_clip_snap_targets,
                recording_preview_bounds,
                recording_preview_peaks,
                midi_clip_previews,
                visible_track_window,
                waveform_log_scale,
            });
            let editor = self.editor.clone();
            let editor_args_owned = OwnedEditorViewArgs {
                pixels_per_sample,
                samples_per_bar,
                active_clip_drag: active_clip_drag.cloned(),
                active_target_track: active_clip_target_track.map(str::to_string),
                active_target_valid: active_clip_target_valid,
                active_clip_snap_adjust_samples,
                active_clip_snap_targets: active_clip_snap_targets.to_vec(),
                recording_preview_bounds,
                recording_preview_peaks: recording_preview_peaks.cloned(),
                midi_clip_previews: midi_clip_previews.cloned(),
                visible_track_window,
                waveform_log_scale,
            };
            let editor_body: Element<'_, Message> = lazy(editor_render_hash, move |_| {
                editor.clone().into_view_owned(editor_args_owned.clone())
            })
            .into();
            let editor_with_playhead: Element<'_, Message> = if let Some(x) = playhead_x_timeline {
                Stack::from_vec(vec![
                    editor_body,
                    pin(Self::playhead_line())
                        .position(Point::new(x.max(0.0), 0.0))
                        .into(),
                ])
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            } else {
                editor_body
            };

            let editor_with_menu = if let Some((anchor, menu)) = clip_context_menu_overlay {
                Stack::new()
                    .push(editor_with_playhead)
                    .push(Element::new(context_menu::ContextMenu::new(menu, anchor)))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            } else {
                editor_with_playhead
            };

            let editor_timeline_scrolled = scrollable(
                container(editor_with_menu)
                    .width(Length::Fixed(editor_content_width))
                    .height(Length::Fixed(tracks_total_height)),
            )
            .id(Id::new(EDITOR_TIMELINE_SCROLL_ID))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::hidden(),
            ))
            .on_scroll(|viewport| Message::EditorScrollXPixels(viewport.absolute_offset().x))
            .width(Length::Fill)
            .height(Length::Fixed(tracks_total_height));

            let right_lanes_scrolled = scrollable(editor_timeline_scrolled)
                .id(Id::new(EDITOR_SCROLL_ID))
                .direction(scrollable::Direction::Vertical(
                    scrollable::Scrollbar::hidden(),
                ))
                .on_scroll(|viewport| Message::EditorScrollYChanged(viewport.relative_offset().y))
                .width(Length::Fill)
                .height(Length::Fill);
            let right_lanes_with_scrollbar: Element<'_, Message> = row![
                right_lanes_scrolled,
                VerticalScrollbar::new(
                    tracks_total_height,
                    editor_scroll_y,
                    Message::EditorScrollYChanged,
                )
                .width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH))
                .height(Length::Fill),
            ]
            .spacing(0)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();

            let editor_with_zoom: Element<'_, Message> = Stack::from_vec(vec![
                right_lanes_with_scrollbar,
                canvas(ViewportProbeCanvas {
                    height_bits: self.editor_viewport_height_px.clone(),
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
            ])
            .width(Length::Fill)
            .height(Length::Fill)
            .into();

            let tempo_scrolled: Element<'_, Message> = scrollable(self.tempo.view(TempoViewArgs {
                bpm: tempo,
                time_signature,
                pixels_per_sample,
                playhead_x: playhead_x_timeline.map(|x| x.max(0.0)),
                punch_range_samples,
                session_range_samples,
                clip_snap_edges: clip_snap_edges.clone(),
                snap_mode,
                samples_per_beat,
                samples_per_bar,
                content_width: editor_content_width,
                tempo_points,
                time_signature_points,
                shift_pressed,
                selected_tempo_points,
                selected_time_signature_points,
                timeline_left_inset_px: TIMELINE_LEFT_INSET_PX,
                clip_start_samples: 0,
                sample_rate,
                markers: markers.clone(),
                zoom_target: TimelineZoomTarget::Workspace,
            }))
            .id(Id::new(WORKSPACE_TEMPO_SCROLL_ID))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::hidden(),
            ))
            .on_scroll(|viewport| Message::EditorScrollXPixels(viewport.absolute_offset().x))
            .height(Length::Fixed(self.tempo.height()))
            .into();
            let ruler_scrolled: Element<'_, Message> = scrollable(self.ruler.view(RulerViewArgs {
                playhead_x: playhead_x_timeline.map(|x| x.max(0.0)),
                beat_pixels,
                pixels_per_sample,
                loop_range_samples,
                clip_snap_edges: clip_snap_edges.clone(),
                snap_mode,
                samples_per_beat,
                samples_per_bar,
                content_width: editor_content_width,
                timeline_left_inset_px: TIMELINE_LEFT_INSET_PX,
                clip_start_samples: 0,
                zoom_target: TimelineZoomTarget::Workspace,
            }))
            .id(Id::new(WORKSPACE_RULER_SCROLL_ID))
            .direction(scrollable::Direction::Horizontal(
                scrollable::Scrollbar::hidden(),
            ))
            .on_scroll(|viewport| Message::EditorScrollXPixels(viewport.absolute_offset().x))
            .height(Length::Fixed(self.ruler.height()))
            .into();

            let editor_body: Element<'_, Message> = if let Some(ref track_name) = editor_connections
            {
                let connections_view = connections::canvas_host::tracks(
                    self.state.clone(),
                    Some(track_name.clone()),
                    selected_modulator.cloned(),
                );
                let header = container(
                    row![
                        text(format!("Connections: {}", track_name))
                            .size(12)
                            .color(Color::WHITE),
                        Space::new().width(Length::Fill),
                        button("Plugin List").on_press(Message::Show(Show::TrackPluginList)),
                        button(text("×").size(12).color(Color::WHITE))
                            .width(Length::Fixed(22.0))
                            .height(Length::Fixed(22.0))
                            .padding(0)
                            .style(|theme: &Theme, _status| button::Style {
                                background: None,
                                text_color: theme.palette().text,
                                ..button::Style::default()
                            })
                            .on_press(Message::EditorConnectionsClose),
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
                    background: Some(Background::Color(Color::from_rgb(0.12, 0.12, 0.14))),
                    ..Default::default()
                });
                column![header, connections_view]
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            } else {
                editor_with_zoom
            };

            let session_overview = self.editor.session_overview(
                timeline_samples,
                min_visible_samples as f32,
                editor_scroll_x,
                editor_scroll_y,
                measured_viewport_height.unwrap_or(track_viewport_height),
                &track_heights,
            );
            let right_panel = column![
                container(session_overview)
                    .width(Length::Fill)
                    .height(Length::Fixed(TRACK_SEARCH_HEIGHT))
                    .style(|_theme| crate::style::app_background()),
                tempo_scrolled,
                ruler_scrolled,
                container(editor_body).height(Length::Fill),
            ]
            .width(Length::Fill);

            right_panel.into()
        } else {
            Space::new().into()
        };

        let left_panel = column![
            container("")
                .width(tracks_width)
                .height(Length::Fixed(self.tempo.height()))
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color {
                        r: 0.1,
                        g: 0.1,
                        b: 0.1,
                        a: 1.0,
                    })),
                    ..container::Style::default()
                }),
            container("")
                .width(tracks_width)
                .height(Length::Fixed(self.ruler.height()))
                .style(|_theme| container::Style {
                    background: Some(Background::Color(Color {
                        r: 0.1,
                        g: 0.1,
                        b: 0.1,
                        a: 1.0,
                    })),
                    ..container::Style::default()
                }),
            tracks_scrolled,
        ]
        .width(tracks_width);

        let tracks_splitter = column![
            Space::new().width(Length::Fixed(3.0)).height(Length::Fixed(
                TRACK_SEARCH_HEIGHT + self.tempo.height() + self.ruler.height()
            )),
            mouse_area(
                container("")
                    .width(Length::Fixed(3.0))
                    .height(Length::Fill)
                    .style(move |_theme| container::Style {
                        background: Some(Background::Color(Color {
                            r: 0.7,
                            g: 0.7,
                            b: 0.7,
                            a: if tracks_resize_hovered { 0.95 } else { 0.6 },
                        })),
                        ..container::Style::default()
                    }),
            )
            .on_enter(Message::TracksResizeHover(true))
            .on_exit(Message::TracksResizeHover(false))
            .on_press(Message::TracksResizeStart),
        ];

        let shared_workspace: Element<'_, Message> = match (tracks_visible, editor_visible) {
            (true, true) => row![left_panel, tracks_splitter, right_panel]
                .height(Length::Fixed(workspace_content_height))
                .into(),
            (true, false) => row![left_panel]
                .height(Length::Fixed(workspace_content_height))
                .into(),
            (false, true) => row![right_panel]
                .height(Length::Fixed(workspace_content_height))
                .into(),
            (false, false) => container("")
                .width(Length::Fill)
                .height(Length::Fixed(workspace_content_height))
                .into(),
        };

        let shared_workspace: Element<'_, Message> = {
            let mut stack = Stack::new().push(shared_workspace);
            if let Some((anchor, menu)) = track_context_menu_overlay {
                stack = stack.push(pin(menu).position(Point::new(
                    anchor.x.max(0.0),
                    self.tempo.height() + self.ruler.height() + anchor.y.max(0.0),
                )));
            }
            stack.into()
        };

        let editor_footer: Element<'_, Message> = if editor_visible {
            let h_scroll = HorizontalScrollbar::new(
                editor_content_width,
                editor_scroll_x,
                Message::EditorScrollXChanged,
            )
            .width(Length::Fill)
            .height(Length::Fixed(16.0));

            container(
                row![
                    Space::new().width(Length::Fixed(if tracks_visible {
                        tracks_width_px + 3.0
                    } else {
                        0.0
                    })),
                    container(h_scroll)
                        .width(Length::Fill)
                        .height(Length::Fixed(16.0))
                        .padding(maolan_widgets::iced::Padding {
                            left: 8.0,
                            ..Default::default()
                        }),
                    Space::new().width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH)),
                ]
                .height(Length::Fill)
                .align_y(maolan_widgets::iced::alignment::Vertical::Bottom),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else {
            Space::new().into()
        };

        let workspace_with_footer = Stack::from_vec(vec![
            shared_workspace,
            container(editor_footer)
                .width(Length::Fill)
                .height(Length::Fill)
                .into(),
        ])
        .width(Length::Fill)
        .height(Length::Fill);
        let workspace_body: Element<'_, Message> = if mixer_visible {
            column![
                workspace_with_footer,
                mouse_area(
                    container("")
                        .width(Length::Fill)
                        .height(Length::Fixed(3.0))
                        .style(move |_theme| container::Style {
                            background: Some(Background::Color(Color {
                                r: 0.7,
                                g: 0.7,
                                b: 0.7,
                                a: if mixer_resize_hovered { 0.95 } else { 0.6 },
                            })),
                            ..container::Style::default()
                        }),
                )
                .on_enter(Message::MixerResizeHover(true))
                .on_exit(Message::MixerResizeHover(false))
                .on_press(Message::MixerResizeStart),
                self.mixer.view(
                    mixer_level_edit_track,
                    mixer_level_edit_input,
                    window_width,
                    mixer_scroll_x,
                    modulators_pane_visible,
                    selected_modulator,
                ),
            ]
            .width(Length::Fill)
            .into()
        } else {
            column![workspace_with_footer].width(Length::Fill).into()
        };
        let workspace_drop_zone = container(workspace_body)
            .id(Id::from("workspace-drop-zone"))
            .style(|_theme| crate::style::app_background())
            .width(Length::Fill)
            .height(Length::Fill);
        let workspace = workspace_drop_target(
            workspace_drop_zone.into(),
            track_drag_active,
            session_slot_drag_active,
        );
        CursorOverride::new(
            workspace,
            self.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle
                .is_some()
                .then_some(mouse::Interaction::Pointer),
        )
        .into()
    }

    pub fn mixer_view<'a>(
        &'a self,
        editing_track: Option<&'a str>,
        editing_input: &'a str,
        viewport_width: f32,
        scroll_x: f32,
        modulators_pane_visible: bool,
        selected_modulator: Option<&'a crate::state::Modulator>,
    ) -> Element<'a, Message> {
        self.mixer.view(
            editing_track,
            editing_input,
            viewport_width,
            scroll_x,
            modulators_pane_visible,
            selected_modulator,
        )
    }

    pub fn mixer_strip_width(channels: usize) -> f32 {
        mixer::Mixer::strip_width_for_channels(channels)
    }

    pub fn piano_view<'a>(&'a self, args: WorkspaceViewArgs<'a>) -> Element<'a, Message> {
        let WorkspaceViewArgs {
            playhead_samples,
            pixels_per_sample,
            beat_pixels,
            samples_per_bar,
            snap_mode,
            samples_per_beat,
            shift_pressed,
            mixer_visible: _,
            selected_tempo_points,
            selected_time_signature_points,
            sample_rate,
            ..
        } = args;

        let (
            tempo,
            time_signature,
            tempo_points,
            time_signature_points,
            clip_start_samples,
            clip_length_samples,
            zoom_x,
            markers,
        ) = {
            let state = self.state.read().expect("state lock poisoned");
            let markers = state
                .session_markers
                .iter()
                .map(|m| (m.sample, m.name.clone()))
                .collect::<Vec<_>>();
            (
                state.tempo,
                (state.time_signature_num, state.time_signature_denom),
                state
                    .tempo_points
                    .iter()
                    .map(|p| (p.sample, p.bpm))
                    .collect::<Vec<_>>(),
                state
                    .time_signature_points
                    .iter()
                    .map(|p| (p.sample, p.numerator, p.denominator))
                    .collect::<Vec<_>>(),
                state
                    .piano
                    .as_ref()
                    .map(|roll| roll.clip_start_samples)
                    .unwrap_or(0),
                state
                    .piano
                    .as_ref()
                    .map(|roll| roll.clip_length_samples)
                    .unwrap_or(samples_per_bar.max(1.0) as usize),
                state.piano_zoom_x,
                markers,
            )
        };
        let horizontal_zoom = zoom_x.max(1.0);
        let horizontal_pixels_per_sample = (pixels_per_sample * horizontal_zoom).max(0.0001);
        let horizontal_beat_pixels = (beat_pixels * horizontal_zoom).max(0.0001);
        let timeline_content_width =
            (clip_length_samples.max(1) as f32 * horizontal_pixels_per_sample).max(1.0);
        let playhead_x = clip_playhead_x(
            playhead_samples,
            clip_start_samples,
            horizontal_pixels_per_sample,
        );
        let step_cursor_x = if args.step_recording_active {
            Some(
                (args.step_recording_cursor_samples as f32 * horizontal_pixels_per_sample).max(0.0),
            )
        } else {
            None
        };

        let piano_content = self
            .midi_edit
            .view(
                pixels_per_sample,
                samples_per_bar,
                playhead_x,
                step_cursor_x,
            )
            .map(Message::from);

        container(
            column![
                row![
                    container("")
                        .width(Length::Fixed(TOOLS_STRIP_WIDTH + MAIN_SPLIT_SPACING,))
                        .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(KEYBOARD_WIDTH))
                        .height(Length::Fill),
                    scrollable(container(self.tempo.view(TempoViewArgs {
                        bpm: tempo,
                        time_signature,
                        pixels_per_sample: horizontal_pixels_per_sample,
                        playhead_x,
                        punch_range_samples: None,
                        session_range_samples: None,
                        clip_snap_edges: self.collect_clip_snap_edges(),
                        snap_mode,
                        samples_per_beat,
                        samples_per_bar,
                        content_width: timeline_content_width,
                        tempo_points,
                        time_signature_points,
                        shift_pressed,
                        selected_tempo_points,
                        selected_time_signature_points,
                        timeline_left_inset_px: 0.0,
                        clip_start_samples,
                        sample_rate,
                        markers,
                        zoom_target: TimelineZoomTarget::Piano,
                    })))
                    .id(Id::new(PIANO_TEMPO_SCROLL_ID))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .on_scroll(|viewport| Message::PianoScrollXChanged(
                        viewport.relative_offset().x
                    ))
                    .width(Length::Fill)
                    .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH))
                        .height(Length::Fill),
                ]
                .width(Length::Fill)
                .height(Length::Fixed(self.tempo.height())),
                row![
                    container("")
                        .width(Length::Fixed(TOOLS_STRIP_WIDTH + MAIN_SPLIT_SPACING,))
                        .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(KEYBOARD_WIDTH))
                        .height(Length::Fill),
                    scrollable(container(self.ruler.view(RulerViewArgs {
                        playhead_x,
                        beat_pixels: horizontal_beat_pixels,
                        pixels_per_sample: horizontal_pixels_per_sample,
                        loop_range_samples: None,
                        clip_snap_edges: self.collect_clip_snap_edges(),
                        snap_mode,
                        samples_per_beat,
                        samples_per_bar,
                        content_width: timeline_content_width,
                        timeline_left_inset_px: 0.0,
                        clip_start_samples,
                        zoom_target: TimelineZoomTarget::Piano,
                    })))
                    .id(Id::new(PIANO_RULER_SCROLL_ID))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .on_scroll(|viewport| Message::PianoScrollXChanged(
                        viewport.relative_offset().x
                    ))
                    .width(Length::Fill)
                    .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH))
                        .height(Length::Fill),
                ]
                .width(Length::Fill)
                .height(Length::Fixed(self.ruler.height())),
                piano_content,
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    pub fn pitch_correction_view<'a>(
        &'a self,
        args: WorkspaceViewArgs<'a>,
    ) -> Element<'a, Message> {
        let WorkspaceViewArgs {
            playhead_samples,
            pixels_per_sample,
            beat_pixels,
            samples_per_bar,
            snap_mode,
            samples_per_beat,
            shift_pressed,
            selected_tempo_points,
            selected_time_signature_points,
            sample_rate,
            ..
        } = args;
        let (
            clip_start_samples,
            clip_length_samples,
            zoom_x,
            tempo,
            time_signature,
            tempo_points,
            time_signature_points,
            markers,
        ) = {
            let state = self.state.read().expect("state lock poisoned");
            let markers = state
                .session_markers
                .iter()
                .map(|m| (m.sample, m.name.clone()))
                .collect::<Vec<_>>();
            (
                state
                    .pitch_correction
                    .as_ref()
                    .and_then(|roll| {
                        state
                            .tracks
                            .iter()
                            .find(|track| track.name == roll.track_idx)
                            .and_then(|track| track.audio.clips.get(roll.clip_index))
                    })
                    .map(|clip| clip.start)
                    .unwrap_or(0),
                state
                    .pitch_correction
                    .as_ref()
                    .map(|roll| roll.clip_length_samples)
                    .unwrap_or(samples_per_bar.max(1.0) as usize),
                state.piano_zoom_x,
                state.tempo,
                (state.time_signature_num, state.time_signature_denom),
                state
                    .tempo_points
                    .iter()
                    .map(|p| (p.sample, p.bpm))
                    .collect::<Vec<_>>(),
                state
                    .time_signature_points
                    .iter()
                    .map(|p| (p.sample, p.numerator, p.denominator))
                    .collect::<Vec<_>>(),
                markers,
            )
        };
        let horizontal_zoom = zoom_x.max(1.0);
        let horizontal_pixels_per_sample = (pixels_per_sample * horizontal_zoom).max(0.0001);
        let horizontal_beat_pixels = (beat_pixels * horizontal_zoom).max(0.0001);
        let timeline_content_width =
            (clip_length_samples.max(1) as f32 * horizontal_pixels_per_sample).max(1.0);
        let playhead_x = clip_playhead_x(
            playhead_samples,
            clip_start_samples,
            horizontal_pixels_per_sample,
        );
        let pitch_correction_content = self
            .pitch_correction
            .view(pixels_per_sample, samples_per_bar, playhead_x)
            .map(Message::from);

        container(
            column![
                row![
                    container("")
                        .width(Length::Fixed(TOOLS_STRIP_WIDTH + MAIN_SPLIT_SPACING,))
                        .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(KEYBOARD_WIDTH))
                        .height(Length::Fill),
                    scrollable(container(self.tempo.view(TempoViewArgs {
                        bpm: tempo,
                        time_signature,
                        pixels_per_sample: horizontal_pixels_per_sample,
                        playhead_x,
                        punch_range_samples: None,
                        session_range_samples: None,
                        clip_snap_edges: self.collect_clip_snap_edges(),
                        snap_mode,
                        samples_per_beat,
                        samples_per_bar,
                        content_width: timeline_content_width,
                        tempo_points,
                        time_signature_points,
                        shift_pressed,
                        selected_tempo_points,
                        selected_time_signature_points,
                        timeline_left_inset_px: 0.0,
                        clip_start_samples,
                        sample_rate,
                        markers,
                        zoom_target: TimelineZoomTarget::Piano,
                    })))
                    .id(Id::new(PIANO_TEMPO_SCROLL_ID))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .on_scroll(|viewport| Message::PianoScrollXChanged(
                        viewport.relative_offset().x
                    ))
                    .width(Length::Fill)
                    .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH))
                        .height(Length::Fill),
                ]
                .width(Length::Fill)
                .height(Length::Fixed(self.tempo.height())),
                row![
                    container("")
                        .width(Length::Fixed(TOOLS_STRIP_WIDTH + MAIN_SPLIT_SPACING,))
                        .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(KEYBOARD_WIDTH))
                        .height(Length::Fill),
                    scrollable(container(self.ruler.view(RulerViewArgs {
                        playhead_x,
                        beat_pixels: horizontal_beat_pixels,
                        pixels_per_sample: horizontal_pixels_per_sample,
                        loop_range_samples: None,
                        clip_snap_edges: self.collect_clip_snap_edges(),
                        snap_mode,
                        samples_per_beat,
                        samples_per_bar,
                        content_width: timeline_content_width,
                        timeline_left_inset_px: 0.0,
                        clip_start_samples,
                        zoom_target: TimelineZoomTarget::Piano,
                    })))
                    .id(Id::new(PIANO_RULER_SCROLL_ID))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::hidden(),
                    ))
                    .on_scroll(|viewport| Message::PianoScrollXChanged(
                        viewport.relative_offset().x
                    ))
                    .width(Length::Fill)
                    .height(Length::Fill),
                    container("")
                        .width(Length::Fixed(RIGHT_SCROLL_GUTTER_WIDTH))
                        .height(Length::Fill),
                ]
                .width(Length::Fill)
                .height(Length::Fixed(self.ruler.height())),
                pitch_correction_content,
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::RwLock;

    #[test]
    fn starting_workspace_drag_preserves_child_widget_state() {
        use maolan_widgets::iced::advanced::widget::{Tree, tree};

        let view = |track_drag, slot_drag| {
            workspace_drop_target(Space::new().into(), track_drag, slot_drag)
        };
        let idle = view(false, false);
        let mut tree = Tree::new(idle.as_widget());
        // Mark the otherwise stateless child to detect subtree replacement.
        tree.children[0].state = tree::State::new(42_u32);
        for (track_drag, slot_drag) in [(true, false), (false, false), (false, true)] {
            let next = view(track_drag, slot_drag);
            tree.diff(next.as_widget());
            assert_eq!(*tree.children[0].state.downcast_ref::<u32>(), 42);
        }
    }

    #[test]
    fn update_is_a_no_op() {
        let state = Arc::new(RwLock::new(crate::state::StateData::default()));
        let mut workspace = Workspace::new(state);

        workspace.update(&Message::Cancel);
    }

    #[test]
    fn timeline_sample_to_x_f32_calculates_correctly() {
        let x = timeline_sample_to_x_f32(100.0, 0.5, 10.0);
        assert!((x - 60.0).abs() < 0.01);
    }

    #[test]
    fn timeline_sample_to_x_calculates_correctly() {
        let x = timeline_sample_to_x(100, 0.5, 10.0);
        assert!((x - 60.0).abs() < 0.01);
    }

    #[test]
    fn timeline_x_to_sample_f32_calculates_correctly() {
        let sample = timeline_x_to_sample_f32(60.0, 0.5, 10.0);
        assert!((sample - 100.0).abs() < 0.01);
    }

    #[test]
    fn timeline_x_to_sample_f32_handles_zero_pixels_per_sample() {
        let sample = timeline_x_to_sample_f32(100.0, 0.0, 10.0);
        assert_eq!(sample, 0.0);
    }

    #[test]
    fn timeline_scroll_offset_and_origin_roundtrip() {
        // One bar at 120 BPM / 48 kHz, zoomed to 0.25 px per sample.
        let pps = 0.25_f32;
        let origin = 96_000.0_f32;
        let px = timeline_scroll_offset_px(origin, pps);
        assert!((px - 24_000.0).abs() < 1e-3);
        let back = timeline_scroll_origin_samples(px, pps);
        assert!((back - origin).abs() < 1.0);
        // Degenerate zoom must not divide by zero.
        assert_eq!(timeline_scroll_origin_samples(100.0, 0.0), 0.0);
        assert_eq!(timeline_scroll_offset_px(-50.0, pps), 0.0);
    }

    #[test]
    fn clip_kind_key_returns_expected_values() {
        assert_eq!(view_api::clip_kind_key(crate::state::Kind::Audio), 0);
        assert_eq!(view_api::clip_kind_key(crate::state::Kind::MIDI), 1);
    }

    #[test]
    fn clip_snap_edge_creation() {
        let edge = ClipSnapEdge {
            clip_id: crate::state::ClipId {
                track_idx: "track1".to_string(),
                clip_idx: 0,
                kind: crate::state::Kind::Audio,
            },
            sample: 100,
        };
        assert_eq!(edge.sample, 100);
    }

    #[test]
    fn visible_track_window_creation() {
        let window = VisibleTrackWindow {
            start_index: 0,
            end_index: 5,
            top_padding: 10.0,
            bottom_padding: 20.0,
        };
        assert_eq!(window.start_index, 0);
        assert_eq!(window.end_index, 5);
        assert!((window.top_padding - 10.0).abs() < f32::EPSILON);
    }

    #[test]
    fn compute_visible_track_window_empty() {
        let window = compute_visible_track_window(&[], 0.0, 100.0);
        assert_eq!(window.start_index, 0);
        assert_eq!(window.end_index, 0);
    }

    #[test]
    fn overview_window_without_overscan_shrinks_when_tracks_no_longer_fit() {
        let heights = vec![82.0; 10];
        let fits = compute_visible_track_window_with_overscan(&heights, 0.0, 900.0, 0.0);
        assert_eq!(fits.end_index, 10, "every track fits inside the viewport");

        let resized = compute_visible_track_window_with_overscan(&heights, 0.0, 500.0, 0.0);
        assert!(
            resized.end_index < 10,
            "resized tracks that overflow the viewport narrow the window"
        );

        let taller = vec![150.0; 10];
        let resized_more = compute_visible_track_window_with_overscan(&taller, 0.0, 500.0, 0.0);
        assert!(
            resized_more.end_index < resized.end_index,
            "growing tracks narrows the window further"
        );
    }

    #[test]
    fn overview_window_follows_scroll_without_overscan() {
        let heights = vec![100.0; 10];
        let window = compute_visible_track_window_with_overscan(&heights, 1.0, 400.0, 0.0);
        assert_eq!(
            window.end_index, 10,
            "scrolled to the bottom covers the last track"
        );
        assert!(
            window.start_index > 0,
            "scrolled to the bottom skips the first tracks"
        );
    }

    #[test]
    fn workspace_new_creates_instance() {
        let state = Arc::new(RwLock::new(crate::state::StateData::default()));
        let workspace = Workspace::new(state);
        let _ = &workspace;
    }

    #[test]
    fn clip_playhead_is_relative_to_clip_start() {
        assert_eq!(
            clip_playhead_x(Some(192_000.0), 96_000, 0.5),
            Some(48_000.0)
        );
        assert_eq!(clip_playhead_x(Some(48_000.0), 96_000, 0.5), Some(0.0));
        assert_eq!(clip_playhead_x(None, 96_000, 0.5), None);
    }
}
