use crate::message::Message;
use crate::state::State;
use maolan_widgets::app::message::AppMessage;
use maolan_widgets::app::options::{
    PitchContentKind, PitchCorrectionDetector, PitchCorrectionMode,
};
use maolan_widgets::app::state::*;

pub use maolan_widgets::app::{midi_edit, pitch_correction};

#[derive(Clone)]
pub struct AppStateHandle(pub State);

fn content_kind_from_engine(
    content_kind: maolan_engine::message::PitchContentKind,
) -> PitchContentKind {
    match content_kind {
        maolan_engine::message::PitchContentKind::Instrument => PitchContentKind::Instrument,
        maolan_engine::message::PitchContentKind::Vocal => PitchContentKind::Vocal,
    }
}

fn content_kind_to_engine(
    content_kind: PitchContentKind,
) -> maolan_engine::message::PitchContentKind {
    match content_kind {
        PitchContentKind::Instrument => maolan_engine::message::PitchContentKind::Instrument,
        PitchContentKind::Vocal => maolan_engine::message::PitchContentKind::Vocal,
    }
}

fn detector_from_engine(
    detector: maolan_engine::message::PitchCorrectionDetector,
) -> PitchCorrectionDetector {
    match detector {
        maolan_engine::message::PitchCorrectionDetector::Neural => PitchCorrectionDetector::Neural,
        maolan_engine::message::PitchCorrectionDetector::Classic => {
            PitchCorrectionDetector::Classic
        }
        maolan_engine::message::PitchCorrectionDetector::BasicPitch => {
            PitchCorrectionDetector::Neural
        }
        maolan_engine::message::PitchCorrectionDetector::Vespa => PitchCorrectionDetector::Vespa,
    }
}

fn detector_to_engine(
    detector: PitchCorrectionDetector,
) -> maolan_engine::message::PitchCorrectionDetector {
    match detector {
        PitchCorrectionDetector::Neural => maolan_engine::message::PitchCorrectionDetector::Neural,
        PitchCorrectionDetector::Classic => {
            maolan_engine::message::PitchCorrectionDetector::Classic
        }
        PitchCorrectionDetector::Vespa => maolan_engine::message::PitchCorrectionDetector::Vespa,
    }
}

fn mode_from_engine(mode: maolan_engine::message::PitchCorrectionMode) -> PitchCorrectionMode {
    match mode {
        maolan_engine::message::PitchCorrectionMode::Resynth => PitchCorrectionMode::Resynth,
        maolan_engine::message::PitchCorrectionMode::Shift => PitchCorrectionMode::Shift,
    }
}

fn mode_to_engine(mode: PitchCorrectionMode) -> maolan_engine::message::PitchCorrectionMode {
    match mode {
        PitchCorrectionMode::Resynth => maolan_engine::message::PitchCorrectionMode::Resynth,
        PitchCorrectionMode::Shift => maolan_engine::message::PitchCorrectionMode::Shift,
    }
}

impl AppState for AppStateHandle {
    fn piano_snapshot(&self) -> PianoSnapshot {
        let state = self.0.read().expect("state lock poisoned");
        PianoSnapshot {
            roll: state.piano.clone(),
            zoom_x: state.piano_zoom_x,
            zoom_y: state.piano_zoom_y,
            control: state.control,
            alt: state.alt,
            shift: state.shift,
            scale_root: state.piano_scale_root,
            scale: state.piano_scale,
            hide_out_of_scale: state.piano_hide_out_of_scale,
            pitch_rows: state.piano_pitch_rows(),
            drag_hovered_note: state.piano_drag_hovered_note,
            drag_highlight_active: state.piano_drag_highlight_active,
            selected_notes: state.piano_selected_notes.clone(),
            selecting_rect: state.piano_selecting_rect,
            dragging_notes: state.piano_dragging_notes.clone(),
            resizing_note: state.piano_resizing_note.clone(),
            creating_note: state.piano_creating_note,
        }
    }

    fn controller_snapshot(&self) -> ControllerSnapshot {
        let state = self.0.read().expect("state lock poisoned");
        ControllerSnapshot {
            roll: state.piano.clone(),
            lane: state.piano_controller_lane,
            controller_kind: state.piano_controller_kind,
            rpn_kind: state.piano_rpn_kind,
            nrpn_kind: state.piano_nrpn_kind,
            zoom_x: state.piano_zoom_x,
            control: state.control,
            alt: state.alt,
            selected_notes: state.piano_selected_notes.clone(),
        }
    }

    fn midi_edit_snapshot(&self) -> MidiEditSnapshot {
        let state = self.0.read().expect("state lock poisoned");
        let editor_view_mode = state
            .piano
            .as_ref()
            .and_then(|piano| {
                state
                    .tracks
                    .iter()
                    .find(|track| track.name == piano.track_idx)
            })
            .map(|track| track.midi.editor_view_mode)
            .unwrap_or_default();
        MidiEditSnapshot {
            roll: state.piano.clone(),
            editor_view_mode,
            zoom_x: state.piano_zoom_x,
            zoom_y: state.piano_zoom_y,
            humanize_time_amount: state.piano_humanize_time_amount,
            humanize_velocity_amount: state.piano_humanize_velocity_amount,
            groove_amount: state.piano_groove_amount,
            scale_chord_selection: state.piano_scale_chord_selection,
            velocity_shape_amount: state.piano_velocity_shape_amount,
            velocity_kind: state.piano_velocity_kind,
            controller_lane: state.piano_controller_lane,
            controller_lane_full_height: state.piano_controller_lane_full_height,
            controller_kind: state.piano_controller_kind,
            rpn_kind: state.piano_rpn_kind,
            nrpn_kind: state.piano_nrpn_kind,
            scale_root: state.piano_scale_root,
            scale: state.piano_scale,
            hide_out_of_scale: state.piano_hide_out_of_scale,
            pitch_rows: state.piano_pitch_rows(),
            show_note_names: state.piano_show_note_names,
            scroll_x: state.piano_scroll_x,
            scroll_y: state.piano_scroll_y,
            selected_notes: state.piano_selected_notes.clone(),
            selecting_rect: state.piano_selecting_rect,
            drag_hovered_note: state.piano_drag_hovered_note,
            drag_highlight_active: state.piano_drag_highlight_active,
            selected_sysex: state.piano_selected_sysex,
            sysex_hex_input: state.piano_sysex_hex_input.clone(),
            sysex_panel_open: state.piano_sysex_panel_open,
            sysex_scroll_y: state.piano_sysex_scroll_y,
            tempo: state.tempo,
            shift: state.shift,
            drag_audition_note: state.piano_drag_audition_note,
        }
    }

    fn pitch_correction_snapshot(&self) -> PitchCorrectionSnapshot {
        let state = self.0.read().expect("state lock poisoned");
        let layers = state
            .pitch_correction
            .as_ref()
            .and_then(|pitch| {
                state
                    .tracks
                    .iter()
                    .find(|track| track.name == pitch.track_idx)
                    .and_then(|track| track.audio.clips.get(pitch.clip_index))
            })
            .map(|clip| {
                clip.layers
                    .iter()
                    .map(|layer| PitchCorrectionLayer {
                        id: layer.id.clone(),
                        name: layer.name.clone(),
                        color: layer.color,
                        generated: matches!(
                            layer.kind,
                            maolan_engine::message::AudioClipLayerKind::Harmony { .. }
                        ),
                        muted: layer.muted,
                        solo: layer.solo,
                        source_layer_id: match &layer.kind {
                            maolan_engine::message::AudioClipLayerKind::Harmony {
                                source_layer_id,
                            } => Some(source_layer_id.clone()),
                            _ => None,
                        },
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let content_kind = state
            .pitch_correction
            .as_ref()
            .and_then(|pitch| {
                state
                    .tracks
                    .iter()
                    .find(|track| track.name == pitch.track_idx)
                    .and_then(|track| track.audio.clips.get(pitch.clip_index))
            })
            .map(|clip| clip.content_kind)
            .unwrap_or_default();
        PitchCorrectionSnapshot {
            zoom_x: state.piano_zoom_x,
            zoom_y: state.piano_zoom_y,
            scroll_x: state.piano_scroll_x,
            scroll_y: state.piano_scroll_y,
            roll: state.pitch_correction.clone(),
            selected_points: state.pitch_correction_selected_points.clone(),
            dragging_points: state.pitch_correction_dragging_points.clone(),
            selecting_rect: state.pitch_correction_selecting_rect,
            frame_likeness: state.pitch_correction_frame_likeness,
            inertia_ms: state.pitch_correction_inertia_ms,
            formant_compensation: state.pitch_correction_formant_compensation,
            vibrato_depth: state.pitch_correction_vibrato_depth,
            content_kind: content_kind_from_engine(content_kind),
            detector: detector_from_engine(state.pitch_correction_detector),
            mode: mode_from_engine(state.pitch_correction_mode),
            layers,
            active_layers: state.pitch_correction_active_layers.clone(),
            primary_layer: state.pitch_correction_primary_layer.clone(),
            drag_audition_note: state.piano_drag_audition_note,
        }
    }
}

impl From<AppMessage> for Message {
    fn from(message: AppMessage) -> Self {
        match message {
            AppMessage::None => Message::None,
            AppMessage::PianoZoomXChanged(field0) => Message::PianoZoomXChanged(field0),
            AppMessage::PianoZoomYChanged(field0) => Message::PianoZoomYChanged(field0),
            AppMessage::PianoScrollChanged { x, y } => Message::PianoScrollChanged { x, y },
            AppMessage::PianoScrollXChanged(field0) => Message::PianoScrollXChanged(field0),
            AppMessage::PianoScrollYChanged(field0) => Message::PianoScrollYChanged(field0),
            AppMessage::PianoSysExScrollYChanged(field0) => {
                Message::PianoSysExScrollYChanged(field0)
            }
            AppMessage::PianoKeyPressed(field0, field1) => Message::PianoKeyPressed(field0, field1),
            AppMessage::PianoKeyReleased(field0) => Message::PianoKeyReleased(field0),
            AppMessage::PianoKeyHover(field0) => Message::PianoKeyHover(field0),
            AppMessage::PianoNoteClick {
                note_index,
                position,
            } => Message::PianoNoteClick {
                note_index,
                position,
            },
            AppMessage::PianoNotesDrag {
                position,
                note_index,
            } => Message::PianoNotesDrag {
                position,
                note_index,
            },
            AppMessage::PianoNotesEndDrag => Message::PianoNotesEndDrag,
            AppMessage::PitchCorrectionPointClick {
                point_index,
                position,
            } => Message::PitchCorrectionPointClick {
                point_index,
                position,
            },
            AppMessage::PitchCorrectionSnapToNearest { point_index } => {
                Message::PitchCorrectionSnapToNearest { point_index }
            }
            AppMessage::PitchCorrectionPointsDrag { position } => {
                Message::PitchCorrectionPointsDrag { position }
            }
            AppMessage::PitchCorrectionPointsEndDrag => Message::PitchCorrectionPointsEndDrag,
            AppMessage::PitchCorrectionSelectRectStart { position } => {
                Message::PitchCorrectionSelectRectStart { position }
            }
            AppMessage::PitchCorrectionSelectRectDrag { position } => {
                Message::PitchCorrectionSelectRectDrag { position }
            }
            AppMessage::PitchCorrectionSelectRectEnd => Message::PitchCorrectionSelectRectEnd,
            AppMessage::PitchCorrectionClearSelection => Message::PitchCorrectionClearSelection,
            AppMessage::PitchCorrectionLayerSelected(layer_id) => {
                Message::PitchCorrectionLayerSelected(layer_id)
            }
            AppMessage::PitchCorrectionVibratoDepthChanged(depth) => {
                Message::PitchCorrectionVibratoDepthChanged(depth)
            }
            AppMessage::PitchCorrectionCopyHarmony => Message::PitchCorrectionCopyHarmony,
            AppMessage::PitchCorrectionDrawNote { position } => {
                Message::PitchCorrectionDrawNote { position }
            }
            AppMessage::PitchCorrectionLayerMuteChanged { layer_id, muted } => {
                Message::PitchCorrectionLayerMuteChanged { layer_id, muted }
            }
            AppMessage::PitchCorrectionLayerSoloChanged { layer_id, solo } => {
                Message::PitchCorrectionLayerSoloChanged { layer_id, solo }
            }
            AppMessage::PitchCorrectionFrameLikenessChanged(field0) => {
                Message::PitchCorrectionFrameLikenessChanged(field0)
            }
            AppMessage::PitchCorrectionInertiaChanged(field0) => {
                Message::PitchCorrectionInertiaChanged(field0)
            }
            AppMessage::PitchCorrectionFormantCompensationChanged(field0) => {
                Message::PitchCorrectionFormantCompensationChanged(field0)
            }
            AppMessage::PitchCorrectionContentKindChanged(field0) => {
                Message::PitchCorrectionContentKindChanged(content_kind_to_engine(field0))
            }
            AppMessage::PitchCorrectionDetectorChanged(field0) => {
                Message::PitchCorrectionDetectorChanged(detector_to_engine(field0))
            }
            AppMessage::PitchCorrectionModeChanged(field0) => {
                Message::PitchCorrectionModeChanged(mode_to_engine(field0))
            }
            AppMessage::PianoNoteResizeStart {
                note_index,
                position,
                resize_start,
            } => Message::PianoNoteResizeStart {
                note_index,
                position,
                resize_start,
            },
            AppMessage::PianoNoteResizeDrag { position } => {
                Message::PianoNoteResizeDrag { position }
            }
            AppMessage::PianoNoteResizeEnd => Message::PianoNoteResizeEnd,
            AppMessage::PianoSelectRectStart { position } => {
                Message::PianoSelectRectStart { position }
            }
            AppMessage::PianoSelectRectDrag { position } => {
                Message::PianoSelectRectDrag { position }
            }
            AppMessage::PianoSelectRectEnd => Message::PianoSelectRectEnd,
            AppMessage::PianoCreateNoteStart { position, repeat } => {
                Message::PianoCreateNoteStart { position, repeat }
            }
            AppMessage::PianoCreateNoteDrag { position } => {
                Message::PianoCreateNoteDrag { position }
            }
            AppMessage::PianoCreateNoteEnd { position } => Message::PianoCreateNoteEnd { position },
            AppMessage::PianoAdjustVelocity { note_index, delta } => {
                Message::PianoAdjustVelocity { note_index, delta }
            }
            AppMessage::PianoSetVelocity {
                note_index,
                velocity,
            } => Message::PianoSetVelocity {
                note_index,
                velocity,
            },
            AppMessage::PianoAdjustController {
                controller_index,
                delta,
            } => Message::PianoAdjustController {
                controller_index,
                delta,
            },
            AppMessage::PianoSetControllerValue {
                controller_index,
                value,
            } => Message::PianoSetControllerValue {
                controller_index,
                value,
            },
            AppMessage::PianoInsertControllers { controllers } => {
                Message::PianoInsertControllers { controllers }
            }
            AppMessage::PianoSysExSelect(field0) => Message::PianoSysExSelect(field0),
            AppMessage::PianoSysExOpenEditor(field0) => Message::PianoSysExOpenEditor(field0),
            AppMessage::PianoSysExCloseEditor => Message::PianoSysExCloseEditor,
            AppMessage::PianoSysExHexInput(field0) => Message::PianoSysExHexInput(field0),
            AppMessage::PianoSysExAdd => Message::PianoSysExAdd,
            AppMessage::PianoSysExUpdate => Message::PianoSysExUpdate,
            AppMessage::PianoSysExDelete => Message::PianoSysExDelete,
            AppMessage::PianoSysExMove { index, sample } => {
                Message::PianoSysExMove { index, sample }
            }
            AppMessage::DrumNoteSelected(field0) => Message::DrumNoteSelected(field0),
            AppMessage::DrumNoteDragHover { note_index } => {
                Message::DrumNoteDragHover { note_index }
            }
            AppMessage::DrumNoteDragEnd => Message::DrumNoteDragEnd,
            AppMessage::DrumNoteCreate {
                start_sample,
                end_sample,
                pitch,
                repeat,
            } => Message::DrumNoteCreate {
                start_sample,
                end_sample,
                pitch,
                repeat,
            },
            AppMessage::DrumNoteDelete(field0) => Message::DrumNoteDelete(field0),
            AppMessage::DrumNoteMove {
                note_index,
                delta_samples,
                target_pitch,
            } => Message::DrumNoteMove {
                note_index,
                delta_samples,
                target_pitch,
            },
            AppMessage::DrumSelectRectStart { position } => {
                Message::DrumSelectRectStart { position }
            }
            AppMessage::DrumSelectRectDrag { position } => Message::DrumSelectRectDrag { position },
            AppMessage::DrumSelectRectEnd => Message::DrumSelectRectEnd,
            AppMessage::PianoControllerLaneSelected(field0) => {
                Message::PianoControllerLaneSelected(field0)
            }
            AppMessage::PianoControllerLaneFullHeightToggled => {
                Message::PianoControllerLaneFullHeightToggled
            }
            AppMessage::MidiEditorViewModeSelected(field0) => {
                Message::MidiEditorViewModeSelected(field0)
            }
            AppMessage::PianoControllerKindSelected(field0) => {
                Message::PianoControllerKindSelected(field0)
            }
            AppMessage::PianoVelocityKindSelected(field0) => {
                Message::PianoVelocityKindSelected(field0)
            }
            AppMessage::PianoRpnKindSelected(field0) => Message::PianoRpnKindSelected(field0),
            AppMessage::PianoNrpnKindSelected(field0) => Message::PianoNrpnKindSelected(field0),
            AppMessage::PianoScaleSelectedNotes => Message::PianoScaleSelectedNotes,
            AppMessage::PianoScaleRootSelected(field0) => Message::PianoScaleRootSelected(field0),
            AppMessage::PianoHideOutOfScale(field0) => Message::PianoHideOutOfScale(field0),
            AppMessage::PianoShowNoteNames(field0) => Message::PianoShowNoteNames(field0),
            AppMessage::PianoChordSelectedNotes => Message::PianoChordSelectedNotes,
            AppMessage::PianoScaleChordSelected(field0) => Message::PianoScaleChordSelected(field0),
            AppMessage::PianoLegatoSelectedNotes => Message::PianoLegatoSelectedNotes,
            AppMessage::PianoVelocityShapeSelectedNotes => Message::PianoVelocityShapeSelectedNotes,
            AppMessage::PianoVelocityShapeAmountChanged(field0) => {
                Message::PianoVelocityShapeAmountChanged(field0)
            }
            AppMessage::PianoQuantizeSelectedNotes => Message::PianoQuantizeSelectedNotes,
            AppMessage::PianoHumanizeSelectedNotes => Message::PianoHumanizeSelectedNotes,
            AppMessage::PianoGrooveSelectedNotes => Message::PianoGrooveSelectedNotes,
            AppMessage::PianoHumanizeTimeAmountChanged(field0) => {
                Message::PianoHumanizeTimeAmountChanged(field0)
            }
            AppMessage::PianoHumanizeVelocityAmountChanged(field0) => {
                Message::PianoHumanizeVelocityAmountChanged(field0)
            }
            AppMessage::PianoGrooveAmountChanged(field0) => {
                Message::PianoGrooveAmountChanged(field0)
            }
            AppMessage::PianoDeleteNotes { note_indices } => {
                Message::PianoDeleteNotes { note_indices }
            }
            AppMessage::PianoDeleteControllers { controller_indices } => {
                Message::PianoDeleteControllers { controller_indices }
            }
            AppMessage::PianoSetMpeValue {
                note_index,
                lane,
                point_index,
                value,
            } => Message::PianoSetMpeValue {
                note_index,
                lane,
                point_index,
                value,
            },
            AppMessage::PianoInsertMpePoints {
                note_index,
                lane,
                points,
            } => Message::PianoInsertMpePoints {
                note_index,
                lane,
                points,
            },
            AppMessage::PianoDeleteMpePoints {
                note_index,
                lane,
                point_indices,
            } => Message::PianoDeleteMpePoints {
                note_index,
                lane,
                point_indices,
            },
            AppMessage::ClipExportPitchCorrectionMidi {
                track_idx,
                clip_idx,
            } => Message::ClipExportPitchCorrectionMidi {
                track_idx,
                clip_idx,
            },
        }
    }
}
