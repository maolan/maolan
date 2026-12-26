use super::*;
use crate::consts::state_track::{TRACK_MIN_HEIGHT, TRACK_SUBTRACK_MIN_HEIGHT};
use crate::consts::widget_piano::{
    H_ZOOM_MAX, H_ZOOM_MIN, KEYBOARD_WIDTH, MAIN_SPLIT_SPACING, PITCH_MAX,
    RIGHT_SCROLL_GUTTER_WIDTH, TOOLS_STRIP_WIDTH,
};
use crate::message::SnapMode;
#[cfg(test)]
use crate::message::TrackAutomationTarget;
use maolan_engine::message::PluginGraphNode;
mod audio_editor;
mod automation;
mod clip_snapping;
mod clips;
mod core;
mod dialogs;
mod export;
mod generate;
mod helpers;
mod live_session;
mod modulators;
mod piano;
mod plugins;
mod response;
mod response_events;
mod response_freeze_meter;
mod response_session_state;
mod response_state;
mod response_timing_state;
mod response_track;
mod routing;
mod session;
mod session_io;
mod show;
mod timing;
mod track_selection;
mod tracks;
mod transport;
mod ui;
mod vocal;

const CLIP_EDGE_SNAP_THRESHOLD_PX: f32 = 12.0;
const TRACK_SETUP_MIN_TRACKS_WIDTH: f32 = 338.6557;

fn native_ui_error_matches(format: &str, error: &str) -> bool {
    if format.eq_ignore_ascii_case("VST3") {
        error.contains("VST3 GUI")
            || error.contains("editor view")
            || error.contains("No GUI view")
            || error.contains("Platform type")
    } else if format.eq_ignore_ascii_case("AU") {
        error.contains("AU GUI") || error.contains("AUv2") || error.contains("No GUI view")
    } else if format.eq_ignore_ascii_case("LV2") {
        error.contains("LV2 GUI")
            || error.contains("LV2 UI")
            || error.contains("No suitable LV2")
            || error.contains("supported LV2")
            || error.contains("only supported on X11")
    } else {
        false
    }
}

fn audio_editor_buffer_from_clip(
    path: &std::path::Path,
    offset: usize,
    length: usize,
) -> Result<maolan_editor::app::AudioBuffer, String> {
    let (samples, channels, sample_rate) =
        maolan_engine::audio_codec::decode_audio_to_f32_interleaved_sync(path)
            .map_err(|err| format!("Failed to open '{}': {err}", path.display()))?;
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    let start = offset.min(frames);
    let end = start.saturating_add(length).min(frames);
    let clipped = if start < end {
        samples[start * channels..end * channels].to_vec()
    } else {
        Vec::new()
    };
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("audio clip")
        .to_string();

    Ok(maolan_editor::app::AudioBuffer::new(
        name,
        std::sync::Arc::new(clipped),
        channels,
        sample_rate,
    ))
}

struct MoveClipSnapArgs<'a> {
    kind: Kind,
    from_track_name: &'a str,
    clip_index: usize,
    offset: f32,
    group_drag_active: bool,
    selected_group: &'a [crate::state::ClipId],
    copy: bool,
}

/// Vertical track delta of a clip group drag: the drop target's position
/// minus the dragged clip's source track position.
pub(crate) fn group_drag_delta(
    state: &crate::state::StateData,
    from_track_name: &str,
    to_track_name: &str,
) -> Option<isize> {
    let from = state
        .tracks
        .iter()
        .position(|t| t.name == from_track_name)?;
    let to = state.tracks.iter().position(|t| t.name == to_track_name)?;
    Some(to as isize - from as isize)
}

/// Target track for one member of a clip group drag: the member's own
/// track shifted by the group delta. Returns `None` when the shifted
/// position is out of range or the track cannot accept the clip kind.
pub(crate) fn group_drag_target<'a>(
    state: &'a crate::state::StateData,
    kind: Kind,
    delta: isize,
    member_track_name: &str,
) -> Option<&'a str> {
    let member_pos = state
        .tracks
        .iter()
        .position(|t| t.name == member_track_name)?;
    let target_pos = member_pos as isize + delta;
    if target_pos < 0 || target_pos as usize >= state.tracks.len() {
        return None;
    }
    let source = &state.tracks[member_pos];
    let target = &state.tracks[target_pos as usize];
    let compatible = match kind {
        Kind::Audio => {
            !target.is_folder && target.audio.ins > 0 && target.audio.ins == source.audio.ins
        }
        Kind::MIDI => !target.is_folder && target.midi.ins > 0,
    };
    compatible.then_some(target.name.as_str())
}

/// Initial geometry of every selected clip of `kind` when the dragged clip
/// is part of the selection, so a resize/stretch gesture applies to the
/// whole selection. Empty when the drag is not a group resize.
pub(crate) fn clip_resize_group(
    state: &crate::state::StateData,
    kind: Kind,
    track_name: &str,
    clip_index: usize,
) -> Vec<crate::state::ClipResizeGroupMember> {
    let dragged = crate::state::ClipId {
        track_idx: track_name.to_string(),
        clip_idx: clip_index,
        kind,
    };
    if !state.selected_clips.contains(&dragged) {
        return Vec::new();
    }
    let members = state
        .selected_clips
        .iter()
        .filter(|id| id.kind == kind)
        .filter_map(|id| {
            let track = state.tracks.iter().find(|t| t.name == id.track_idx)?;
            let (locked, start, length, offset) = match kind {
                Kind::Audio => track
                    .audio
                    .clips
                    .get(id.clip_idx)
                    .map(|c| (c.take_lane_locked, c.start, c.length, c.offset)),
                Kind::MIDI => track
                    .midi
                    .clips
                    .get(id.clip_idx)
                    .map(|c| (c.take_lane_locked, c.start, c.length, c.offset)),
            }?;
            if locked {
                return None;
            }
            Some(crate::state::ClipResizeGroupMember {
                clip: id.clone(),
                initial_start: start,
                initial_length: length,
                initial_offset: offset,
            })
        })
        .collect::<Vec<_>>();
    if members.len() > 1 {
        members
    } else {
        Vec::new()
    }
}

impl Maolan {
    /// Compute the `ClipMove` actions for dropping a drag of the selected
    /// clips. Returns `None` when the drag is not a group drag (fewer than
    /// two selected clips, or the dragged clip is not part of the selection);
    /// the caller then moves only the dragged clip.
    ///
    /// Every selected audio and MIDI clip moves by the same sample offset and
    /// the same vertical track delta as the dragged clip; clips whose computed
    /// target track is missing or incompatible stay in place.
    pub(super) fn selected_group_clip_moves(
        state: &crate::state::StateData,
        kind: Kind,
        from_track_name: &str,
        dragged_clip_index: usize,
        to_track_name: &str,
        offset_samples: f32,
        snap_adjust_samples: f32,
        input_channel: usize,
        copy: bool,
    ) -> Option<Vec<Action>> {
        let mut selected: Vec<crate::state::ClipId> =
            state.selected_clips.iter().cloned().collect();
        let dragged_selected = selected.iter().any(|id| {
            id.track_idx == from_track_name && id.clip_idx == dragged_clip_index && id.kind == kind
        });
        if selected.len() < 2 || !dragged_selected {
            return None;
        }
        let delta = group_drag_delta(state, from_track_name, to_track_name)?;
        // Removing clips from a track shifts the indices of the clips that
        // follow them, so move each track's clips from the back; copying
        // leaves the source indices intact, so keep the ascending order.
        selected.sort_unstable_by(|a, b| match a.track_idx.cmp(&b.track_idx) {
            std::cmp::Ordering::Equal if copy => a.clip_idx.cmp(&b.clip_idx),
            std::cmp::Ordering::Equal => b.clip_idx.cmp(&a.clip_idx),
            other => other,
        });
        let mut moves = Vec::with_capacity(selected.len());
        for id in selected {
            let Some(target_name) = group_drag_target(state, id.kind, delta, &id.track_idx) else {
                continue;
            };
            let Some(source) = state.tracks.iter().find(|t| t.name == id.track_idx) else {
                continue;
            };
            if let Some(action) = Self::timeline_clip_move(
                source,
                id.kind,
                id.clip_idx,
                target_name,
                offset_samples + snap_adjust_samples,
                input_channel,
                copy,
            ) {
                moves.push(action);
            }
        }
        Some(moves)
    }

    pub(super) fn request_quit(&self) -> Task<Message> {
        self.send(Action::Quit)
    }

    pub(super) fn request_window_close(&mut self) -> Task<Message> {
        if self.session_ops.is_dirty() {
            self.modal = Some(Show::UnsavedChanges);
            self.state.write().expect("state lock poisoned").message =
                "Unsaved changes detected. Save, discard, or cancel.".to_string();
            Task::none()
        } else {
            self.request_quit()
        }
    }

    pub(crate) fn try_send_engine(&self, message: EngineMessage) {
        if let Err(err) = CLIENT.sender.try_send(message) {
            self.state.write().expect("state lock poisoned").message =
                format!("Engine busy; command dropped ({err})");
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let _timing = crate::gui::timing_trace::Span::new("update", Some(&message));
        struct SyncLogOnDrop(*mut Maolan);

        impl Drop for SyncLogOnDrop {
            fn drop(&mut self) {
                unsafe {
                    (*self.0).sync_message_log_from_state();
                }
            }
        }

        let _sync_log_on_drop = SyncLogOnDrop(self as *mut _);
        if self.transfer.export_in_progress
            && !matches!(
                message,
                Message::None
                    | Message::Response(_)
                    | Message::EngineEvent(_)
                    | Message::EngineQueryReply(_)
                    | Message::ExportProgress { .. }
                    | Message::Cancel
                    | Message::PlaybackTick
                    | Message::MeterPollTick
                    | Message::AutosaveSnapshotTick
                    | Message::RecordingPreviewTick
                    | Message::RecordingPreviewPeaksTick
                    | Message::DrainAudioPeakUpdates
                    | Message::SendMessageFinished(_)
                    | Message::SessionRestoreSendFinished(_)
                    | Message::ImportProgress { .. }
                    | Message::ImportFinished { .. }
                    | Message::ImportPreparedAudioPeaks { .. }
                    | Message::ClipOpenPitchCorrectionProgress { .. }
                    | Message::TrackTemplatesLoaded(_, _)
                    | Message::PreferencesDevicesLoaded { .. }
                    | Message::AudioEditorBufferLoaded { .. }
                    | Message::MidiClipPreviewLoaded { .. }
                    | Message::ClipPitchCorrectionResynthFinished { .. }
                    | Message::ClipVocalConversionProgress { .. }
                    | Message::ClipVocalConversionFinished { .. }
                    | Message::ClipStretchFinished { .. }
                    | Message::ClipOpenPitchCorrectionFinished { .. }
                    | Message::GenerateAudioProgress { .. }
                    | Message::GenerateAudioFinished(_)
                    | Message::GenerateMidiProgress { .. }
                    | Message::GenerateMidiFinished(_)
                    | Message::MouseReleased
                    | Message::ShiftReleased
                    | Message::CtrlReleased
                    | Message::ControlReleased
                    | Message::AltReleased
                    | Message::WindowResized(_)
            )
        {
            return Task::none();
        }
        // Keyboard shortcuts can still arrive while the loading view is shown.
        if self.session_ops.session_restore_in_progress
            && matches!(
                message,
                Message::ToggleTransport
                    | Message::TransportPlay
                    | Message::TransportPause
                    | Message::TransportRecordToggle
                    | Message::SessionSlotPressed { .. }
                    | Message::SessionScenePressed(_)
                    | Message::SessionNavLaunch
            )
        {
            return Task::none();
        }
        if self.handle_simple_ui_message(&message) {
            self.update_children(&message);
            return Task::none();
        }
        if let Some(task) = self.handle_core_message(&message) {
            self.update_children(&message);
            return task;
        }
        if let Some(task) = self.handle_session_io_message(message.clone()) {
            return task;
        }
        if let Some(task) = self.handle_live_session_message(message.clone()) {
            return task;
        }
        if let Some(task) = self.handle_track_selection_message(message.clone()) {
            return task;
        }
        if let Some(task) = self.handle_plugin_message(message.clone()) {
            return task;
        }
        if let Message::AudioEditor(editor_message) = &message
            && maolan_editor::app::message_edits_document(editor_message)
        {
            self.session_ops.has_unsaved_changes = true;
        }
        if matches!(
            message,
            Message::ClipGrooveShow { .. }
                | Message::ClipRenameShow { .. }
                | Message::ClipToggleFade { .. }
                | Message::ClipSetMuted { .. }
                | Message::ClipAssignToSessionSlot { .. }
                | Message::ClipOpenPitchCorrection { .. }
                | Message::ClipSeparateVespa { .. }
                | Message::UngroupClip { .. }
                | Message::GroupSelectedClips
        ) {
            self.state
                .write()
                .expect("state lock poisoned")
                .clip_context_menu = None;
        }
        if matches!(
            message,
            Message::TrackAutomationToggleLane { .. }
                | Message::TrackRenameShow(_)
                | Message::TrackAutomationCycleMode { .. }
                | Message::TrackTemplateSaveShow(_)
                | Message::TrackFreezeToggle { .. }
                | Message::TrackFreezeFlatten { .. }
                | Message::TrackToggleFolder { .. }
                | Message::TrackSetFolder { .. }
                | Message::TrackSetParent { .. }
                | Message::TrackMidiLearnArm { .. }
                | Message::TrackMidiLearnClear { .. }
                | Message::TrackAddReturn(_)
                | Message::TrackAddSend(_)
                | Message::Request(_)
                | Message::Show(_)
        ) {
            self.state
                .write()
                .expect("state lock poisoned")
                .track_context_menu = None;
        }
        if matches!(
            message,
            Message::SessionSlotPressed { .. }
                | Message::SessionSlotSetPlayStopIcon { .. }
                | Message::SessionScenePressed(_)
                | Message::SessionStopTrackPressed(_)
                | Message::SessionStopAllPressed
                | Message::SessionSlotDoubleClick { .. }
                | Message::SessionSlotClearRef { .. }
                | Message::SessionSlotDuplicate { .. }
                | Message::SessionSlotDragStart { .. }
                | Message::SessionSlotDropped { .. }
                | Message::SessionSlotRecord { .. }
                | Message::SessionMidiLearnArm { .. }
                | Message::SessionMidiLearnClear { .. }
                | Message::SessionSceneRenameShow(_)
                | Message::SessionSceneRemove(_)
                | Message::SessionSceneSetColor { .. }
                | Message::SessionSceneClearColor(_)
                | Message::SessionSceneSetTempo { .. }
                | Message::SessionSceneSetLaunchQuantization { .. }
        ) {
            let mut state = self.state.write().expect("state lock poisoned");
            state.session_slot_context_menu = None;
            state.session_scene_context_menu = None;
        }
        match message {
            Message::Show(ref show) => return self.handle_show_message(show),
            Message::BranchInput(_)
            | Message::BranchCreate(_)
            | Message::BranchSwitch(_)
            | Message::BranchMerge(_)
            | Message::BranchResetHard(_)
            | Message::BranchCopyTrack { .. } => return self.handle_branch_message(message),
            Message::AddTrack(crate::message::AddTrack::TrackType(_))
            | Message::AddTrack(crate::message::AddTrack::MixerSelected(_))
            | Message::AddTrack(crate::message::AddTrack::MixersDiscovered(_))
            | Message::TrackToggleFolder { .. }
            | Message::TrackSetFolder { .. }
            | Message::TrackSetParent { .. }
            | Message::TrackMidiLaneChannelSelected { .. }
            | Message::TrackSetupToggle(_)
            | Message::TrackMidiSetupChannelSelected { .. }
            | Message::MpeConfigShow { .. }
            | Message::MpeConfigSetZone { .. }
            | Message::MpeConfigSetPitchBendSensitivity { .. }
            | Message::TrackSettingsInputLatencyChanged(_)
            | Message::TrackSettingsOutputLatencyChanged(_)
            | Message::TrackSettingsApply
            | Message::TrackAddReturn(_)
            | Message::TrackAddSend(_)
            | Message::TrackMidiLearnArm { .. }
            | Message::TrackMidiLearnClear { .. }
            | Message::GlobalMidiLearnArm { .. }
            | Message::GlobalMidiLearnClear { .. }
            | Message::SessionMidiLearnArm { .. }
            | Message::SessionMidiLearnClear { .. }
            | Message::TrackColorChanged { .. }
            | Message::TrackColorClear(_)
            | Message::RemoveSelectedTracks
            | Message::TrackRenameShow(_)
            | Message::TrackRenameInput(_)
            | Message::TemplateSaveInput(_)
            | Message::TrackRenameConfirm
            | Message::TrackRenameCancel
            | Message::TrackTemplateSaveShow(_)
            | Message::TrackTemplateSaveInput(_)
            | Message::TrackTemplateSaveConfirm
            | Message::TrackTemplateSaveCancel
            | Message::TrackContextMenuHover { .. }
            | Message::TrackContextMenuSubmenuOpen(_)
            | Message::TrackContextMenuSubmenuClose
            | Message::TrackContextMenuToggle(_)
            | Message::TemplateSaveConfirm
            | Message::TemplateSaveCancel
            | Message::RemoveSelected
            | Message::Remove
            | Message::TrackResizeStart(_)
            | Message::TrackResizeHover(_, _)
            | Message::TrackLaneResizeStart { .. }
            | Message::TrackLaneDividerReset { .. }
            | Message::TracksResizeStart
            | Message::MixerResizeStart
            | Message::TrackDrag { .. }
            | Message::TrackDropped(_, _)
            | Message::HandleTrackZones(_)
            | Message::HandleTrackPreviewZones { .. }
            | Message::TrackDragCanceled
            | Message::TrackToggleDiskMonitor { .. }
            | Message::TrackToggleInputMonitor { .. }
            | Message::TrackToggleMidiDiskMonitor { .. }
            | Message::TrackToggleMidiInputMonitor { .. } => {
                return self.handle_tracks_message(message);
            }
            Message::AddTrack(crate::message::AddTrack::Submit)
            | Message::AddTrackFromTemplate { .. }
            | Message::ApplyTemplate(crate::message::ApplyTemplate::Submit)
            | Message::ApplyTrackTemplate { .. }
            | Message::NewFromTemplate(_)
            | Message::NewSession
            | Message::Request(_)
            | Message::RequestBatch(_)
            | Message::MeterPollTick => return self.handle_session_message(message),
            Message::EscapePressed
            | Message::Cancel
            | Message::OpenUrl(_)
            | Message::ConfirmCloseSave
            | Message::ConfirmCloseDiscard
            | Message::ConfirmCloseCancel
            | Message::PreferencesSampleRateSelected(_)
            | Message::PreferencesSnapModeSelected(_)
            | Message::PreferencesMidiSnapModeSelected(_)
            | Message::PreferencesBitDepthSelected(_)
            | Message::PreferencesOscEnabledToggled(_)
            | Message::PreferencesMidiTimecodeModeSelected(_)
            | Message::PreferencesMidiClockModeSelected(_)
            | Message::PreferencesMidiTimecodeFrameRateSelected(_)
            | Message::PreferencesMidiTimecodeOffsetChanged(_)
            | Message::PreferencesOutputDeviceSelected(_)
            | Message::PreferencesInputDeviceSelected(_)
            | Message::PreferencesSave
            | Message::SessionMetadataAuthorInput(_)
            | Message::SessionMetadataAlbumInput(_)
            | Message::SessionMetadataYearInput(_)
            | Message::SessionMetadataTrackNumberInput(_)
            | Message::SessionMetadataGenreInput(_)
            | Message::SessionMetadataSave => return self.handle_dialog_message(message),
            Message::TransportPlay
            | Message::TransportPause
            | Message::TransportStop
            | Message::TransportPanic
            | Message::JumpToStart
            | Message::JumpToEnd
            | Message::PlaybackTick
            | Message::AutosaveSnapshotTick
            | Message::SetLoopRange(_)
            | Message::SetSessionRange(_)
            | Message::SetPunchRange(_) => return self.handle_transport_message(message),
            Message::TempoAdjust(_)
            | Message::TempoPointAdd(_)
            | Message::TempoPointSelect { .. }
            | Message::TempoPointsMove { .. }
            | Message::TempoSelectionDuplicate
            | Message::TempoSelectionResetToPrevious
            | Message::TempoSelectionDelete
            | Message::TimeSignaturePointAdd(_)
            | Message::TimeSignaturePointSelect { .. }
            | Message::TimeSignaturePointsMove { .. }
            | Message::TimeSignatureSelectionDuplicate
            | Message::TimeSignatureSelectionResetToPrevious
            | Message::TimeSignatureSelectionDelete
            | Message::ClearTimingPointSelection
            | Message::TimeSignatureNumeratorAdjust(_)
            | Message::TimeSignatureDenominatorAdjust(_)
            | Message::TempoInputChanged(_)
            | Message::TempoInputCommit
            | Message::TapTempo
            | Message::TimeSignatureNumeratorInputChanged(_)
            | Message::TimeSignatureDenominatorInputChanged(_)
            | Message::TimeSignatureInputCommit => {
                return self.handle_timing_message(message);
            }
            Message::SetSnapMode(_)
            | Message::SetMidiSnapMode(_)
            | Message::ToggleStepRecording
            | Message::StepRecordNote { .. }
            | Message::SetClipSnapTargets(_)
            | Message::RecordingPreviewTick
            | Message::RecordingPreviewPeaksTick
            | Message::TransportRecordToggle => {
                return self.handle_transport_control_message(message);
            }
            Message::ZoomSliderChanged(_)
            | Message::ConnectionsZoomIn
            | Message::ConnectionsZoomOut
            | Message::ConnectionsZoomReset
            | Message::TimelineZoomByScroll(_)
            | Message::EditorScrollXChanged(_)
            | Message::EditorScrollXPixels(_)
            | Message::EditorScrollYChanged(_)
            | Message::MixerScrollXChanged(_)
            | Message::TracksResizeHover(_)
            | Message::TracksFilterInput(_)
            | Message::MixerResizeHover(_)
            | Message::ShortcutsHint(_)
            | Message::ShortcutEditStart(_)
            | Message::ShortcutCaptured(_)
            | Message::ClipResizeHandleHover { hovered: true, .. }
            | Message::ClipResizeHandleHover { hovered: false, .. }
            | Message::MixerLevelEditStart(_)
            | Message::MixerLevelEditInput(_)
            | Message::MixerLevelEditCommit
            | Message::Workspace
            | Message::Mixer
            | Message::ToggleMixerVisibility
            | Message::ToggleTracksVisibility
            | Message::ToggleEditorVisibility
            | Message::ToggleToolbarVisibility
            | Message::MixOSC
            | Message::Session
            | Message::ToggleLogVisibility
            | Message::ToggleWaveformLogScale
            | Message::ToggleShortcutsPane
            | Message::ToggleClipsPane
            | Message::ToggleModulatorsPane
            | Message::ToggleCutIndicator
            | Message::ToggleIoDelay
            | Message::ToggleIoDelayUnit
            | Message::AddIoDelayMeasurement
            | Message::LogViewAction(_) => return self.handle_ui_message(message),
            Message::PianoZoomXChanged(_)
            | Message::PianoTimelineZoomByScroll(_)
            | Message::PianoZoomYChanged(_)
            | Message::PianoScrollChanged { .. }
            | Message::PianoScrollXChanged(_)
            | Message::PianoScrollYChanged(_)
            | Message::PianoSysExScrollYChanged(_)
            | Message::PianoControllerLaneSelected(_)
            | Message::PianoControllerLaneFullHeightToggled
            | Message::MidiEditorViewModeSelected(_)
            | Message::PianoControllerKindSelected(_)
            | Message::PianoVelocityKindSelected(_)
            | Message::PianoRpnKindSelected(_)
            | Message::PianoNrpnKindSelected(_)
            | Message::PianoKeyPressed(_, _)
            | Message::PianoKeyHover(_)
            | Message::PianoKeyReleased(_)
            | Message::PianoNoteClick { .. }
            | Message::PianoNotesDrag { .. }
            | Message::PianoNotesEndDrag
            | Message::PitchCorrectionPointClick { .. }
            | Message::PitchCorrectionSnapToNearest { .. }
            | Message::PitchCorrectionPointsDrag { .. }
            | Message::PitchCorrectionPointsEndDrag
            | Message::PitchCorrectionSelectRectStart { .. }
            | Message::PitchCorrectionSelectRectDrag { .. }
            | Message::PitchCorrectionSelectRectEnd
            | Message::PitchCorrectionClearSelection
            | Message::PitchCorrectionLayerSelected(..)
            | Message::PitchCorrectionVibratoDepthChanged(..)
            | Message::PitchCorrectionCopyHarmony
            | Message::PitchCorrectionDrawNote { .. }
            | Message::PitchCorrectionLayerMuteChanged { .. }
            | Message::PitchCorrectionLayerSoloChanged { .. }
            | Message::SelectAll
            | Message::PitchCorrectionFrameLikenessChanged(_)
            | Message::PitchCorrectionInertiaChanged(_)
            | Message::PitchCorrectionFormantCompensationChanged(_)
            | Message::PitchCorrectionDetectorChanged(_)
            | Message::PitchCorrectionModeChanged(_)
            | Message::ClipPitchCorrectionResynthFinished { .. }
            | Message::PianoNoteResizeStart { .. }
            | Message::PianoNoteResizeDrag { .. }
            | Message::PianoNoteResizeEnd
            | Message::PianoAdjustVelocity { .. }
            | Message::PianoSetVelocity { .. }
            | Message::PianoAdjustController { .. }
            | Message::PianoSetControllerValue { .. }
            | Message::PianoInsertControllers { .. }
            | Message::PianoSysExSelect(_)
            | Message::PianoSysExOpenEditor(_)
            | Message::PianoSysExCloseEditor
            | Message::PianoSysExHexInput(_)
            | Message::PianoSysExAdd
            | Message::PianoSysExUpdate
            | Message::PianoSysExDelete
            | Message::PianoSysExMove { .. }
            | Message::PianoSelectRectStart { .. }
            | Message::PianoSelectRectDrag { .. }
            | Message::PianoSelectRectEnd
            | Message::PianoCreateNoteStart { .. }
            | Message::PianoCreateNoteDrag { .. }
            | Message::PianoCreateNoteEnd { .. }
            | Message::PianoDeleteSelectedNotes
            | Message::PianoDeleteNotes { .. }
            | Message::DrumNoteSelected(_)
            | Message::DrumNoteDragHover { .. }
            | Message::DrumNoteDragEnd
            | Message::DrumNoteCreate { .. }
            | Message::DrumNoteDelete(_)
            | Message::DrumNoteMove { .. }
            | Message::DrumSelectRectStart { .. }
            | Message::DrumSelectRectDrag { .. }
            | Message::DrumSelectRectEnd
            | Message::PianoDeleteControllers { .. }
            | Message::PianoSetMpeValue { .. }
            | Message::PianoInsertMpePoints { .. }
            | Message::PianoDeleteMpePoints { .. }
            | Message::PianoQuantizeSelectedNotes
            | Message::PianoScaleSelectedNotes
            | Message::PianoChordSelectedNotes
            | Message::PianoLegatoSelectedNotes
            | Message::PianoVelocityShapeSelectedNotes
            | Message::PianoHumanizeSelectedNotes
            | Message::PianoGrooveSelectedNotes
            | Message::PianoHumanizeTimeAmountChanged(_)
            | Message::PianoHumanizeVelocityAmountChanged(_)
            | Message::PianoGrooveAmountChanged(_)
            | Message::PianoScaleRootSelected(_)
            | Message::PianoScaleSelected(_)
            | Message::PianoHideOutOfScale(_)
            | Message::PianoShowNoteNames(_)
            | Message::PianoScaleChordSelected(_)
            | Message::PianoVelocityShapeAmountChanged(_)
            | Message::MidiClipPreviewLoaded { .. }
            | Message::OpenMidiPiano { .. } => return self.handle_piano_message(message),
            Message::Response(Ok(_))
            | Message::Response(Err(_))
            | Message::EngineEvent(_)
            | Message::EngineQueryReply(_) => {
                return self.handle_response_message(message);
            }
            Message::TrackFreezeToggle { .. }
            | Message::TrackFreezePrepared { .. }
            | Message::TrackFreezeFlatten { .. }
            | Message::OpenExporter
            | Message::ExportRangeSelected(_)
            | Message::MidiLearnMappingsPanelToggle
            | Message::MidiLearnMappingsReportRequest
            | Message::MidiLearnMappingsExportRequest
            | Message::MidiLearnMappingsImportRequest
            | Message::MidiLearnMappingsClearAllRequest
            | Message::ExportSettingsConfirm
            | Message::ExportFileSelected(Some(_))
            | Message::ExportFileSelected(None)
            | Message::ExportProgress { .. } => return self.handle_export_message(message),
            Message::TrackAutomationToggleLane { .. }
            | Message::TrackAutomationCycleMode { .. }
            | Message::TrackAutomationAddPluginLanes { .. }
            | Message::TrackAutomationLaneInsertPoints { .. }
            | Message::TrackAutomationLaneDeletePoint { .. } => {
                return self.handle_automation_message(message);
            }
            Message::ConnectionViewSelectTrack(_)
            | Message::ConnectionViewDeselectAll
            | Message::ConnectionPositionsChanged
            | Message::ConnectionViewSelectConnection(_)
            | Message::Connections
            | Message::SessionViewConnectionsOpen(_)
            | Message::SessionViewConnectionsClose
            | Message::EditorConnectionsOpen(_)
            | Message::EditorConnectionsClose
            | Message::OpenJackConnections
            | Message::CloseJackConnections
            | Message::JackPortClick { .. }
            | Message::JackDisconnect { .. }
            | Message::OpenHwPorts { .. } => return self.handle_connections_message(message),
            Message::PluginGraphControllerMenuOpen { .. }
            | Message::PluginGraphControllerMenuClose
            | Message::PluginGraphControllerMenuHover(_)
            | Message::PluginGraphShowController { .. }
            | Message::PluginGraphHideController { .. }
            | Message::ToggleSelectedPluginBypass
            | Message::OpenClipPlugins {
                track_idx: _,
                clip_idx: _,
            } => return self.handle_plugin_message_graph(message),
            Message::MarkerLaneCreate { .. }
            | Message::MarkerLaneCreateAtPlayhead
            | Message::MarkerLaneEdit { .. }
            | Message::MarkerNameInput(_)
            | Message::MarkerNameConfirm
            | Message::MarkerNameDelete
            | Message::MarkerNameCancel
            | Message::SelectClip { .. }
            | Message::ClipGrooveShow { .. }
            | Message::ClipGrooveToggleSelected
            | Message::ClipGrooveImport
            | Message::ClipGrooveLibrarySelected(_)
            | Message::ClipGrooveImported(_)
            | Message::ClipGrooveChanged(_)
            | Message::ClipGrooveClose
            | Message::ClipRenameShow { .. }
            | Message::ClipRenameInput(_)
            | Message::ClipRenameConfirm
            | Message::ClipRenameCancel
            | Message::ClipToggleFade { .. }
            | Message::ClipSetMuted { .. }
            | Message::ClipReverse { .. }
            | Message::ClipAssignToSessionSlot { .. }
            | Message::GroupSelectedClips
            | Message::UngroupClip { .. }
            | Message::ClipOpenPitchCorrection { .. }
            | Message::ClipSeparateVespa { .. }
            | Message::ClipVespaSeparationFinished { .. }
            | Message::ClipExportPitchCorrectionMidi { .. }
            | Message::ClipPitchCorrectionMidiFileSelected { path: Some(_), .. }
            | Message::ClipPitchCorrectionMidiFileSelected { path: None, .. }
            | Message::ClipOpenPitchCorrectionProgress { .. }
            | Message::ClipStretchFinished { .. }
            | Message::ClipOpenPitchCorrectionFinished { .. }
            | Message::MousePressed(_)
            | Message::ClipResizeStart(_, _, _, _)
            | Message::FadeResizeStart { .. }
            | Message::MouseMoved(mouse::Event::CursorMoved { .. })
            | Message::EditorMouseMoved(_)
            | Message::MouseReleased
            | Message::ClipDrag(_)
            | Message::HandleClipZones(_)
            | Message::HandleClipPreviewZones(_)
            | Message::PaneClipDragStart { .. }
            | Message::PaneClipDropped { .. }
            | Message::HandlePaneClipDropZones(_) => return self.handle_clips_message(message),
            Message::ClipConvertVocal { .. }
            | Message::ClipVocalConversionCancel
            | Message::ClipVocalConversionProgress { .. }
            | Message::ClipVocalConversionFinished { .. } => {
                return self.handle_vocal_message(message);
            }
            Message::DeselectAll | Message::DeselectClips => {
                return self.handle_selection_message(message);
            }
            Message::OpenFileImporter
            | Message::DeleteUnusedSessionMediaFiles
            | Message::CollectToSession
            | Message::ImportFilesSelected(Some(_))
            | Message::ImportFilesSelected(None)
            | Message::ImportProgress { .. }
            | Message::ImportFinished { .. }
            | Message::ImportPreparedAudioPeaks { .. }
            | Message::TrackTemplatesLoaded(_, _)
            | Message::PreferencesDevicesLoaded { .. }
            | Message::DrainAudioPeakUpdates => {
                return self.handle_session_io_extended_message(message);
            }
            Message::GenerateAudioModelSelected(_)
            | Message::GenerateAudioAceStepLmSelected(_)
            | Message::GenerateAudioPromptAction(_)
            | Message::GenerateAudioTagsInput(_)
            | Message::GenerateAudioBackendSelected(_)
            | Message::GenerateAudioKeyRootChanged(_)
            | Message::GenerateAudioKeyModeChanged(_)
            | Message::GenerateAudioCfgScaleInput(_)
            | Message::GenerateAudioStepsInput(_)
            | Message::GenerateAudioSecondsTotalInput(_)
            | Message::GenerateAudioCancel
            | Message::GenerateAudioSubmit
            | Message::GenerateAudioProgress { .. }
            | Message::GenerateAudioFinished(_)
            | Message::GenerateMidiModelSelected(_)
            | Message::GenerateMidiPromptAction(_)
            | Message::GenerateMidiBackendSelected(_)
            | Message::GenerateMidiKeyRootChanged(_)
            | Message::GenerateMidiKeyModeChanged(_)
            | Message::GenerateMidiBpmInput(_)
            | Message::GenerateMidiTimeSignatureNumInput(_)
            | Message::GenerateMidiTimeSignatureDenomInput(_)
            | Message::GenerateMidiLengthSecondsInput(_)
            | Message::GenerateMidiMaxTokensInput(_)
            | Message::GenerateMidiTopPInput(_)
            | Message::GenerateMidiSeedInput(_)
            | Message::GenerateMidiCancel
            | Message::GenerateMidiSubmit
            | Message::GenerateMidiProgress { .. }
            | Message::GenerateMidiFinished(_) => return self.handle_generate_message(message),
            Message::HwMixer(msg) => {
                return mixosc::app::update(&mut self.hw_mixer, msg).map(Message::HwMixer);
            }
            Message::AudioEditor(maolan_editor::app::Message::Close)
            | Message::AudioEditor(
                maolan_editor::app::Message::Save | maolan_editor::app::Message::SaveAs,
            )
            | Message::AudioEditor(maolan_editor::app::Message::Play)
            | Message::AudioEditor(maolan_editor::app::Message::TogglePlayback)
            | Message::AudioEditor(maolan_editor::app::Message::Stop)
            | Message::AudioEditor(_)
            | Message::OpenAudioEditor { .. }
            | Message::AudioEditorBufferLoaded { .. } => {
                return self.handle_audio_editor_message(message);
            }
            Message::ModulatorAdd
            | Message::ModulatorRemove(_)
            | Message::ModulatorSelect(_)
            | Message::ModulatorToggleTarget { .. }
            | Message::ModulatorToggleSelectedTarget { .. }
            | Message::ModulatorUpdate { .. }
            | Message::ModulatorTargetShow { .. }
            | Message::ModulatorTargetMinInput(_)
            | Message::ModulatorTargetMaxInput(_)
            | Message::ModulatorTargetConfirm
            | Message::ModulatorTargetCancel
            | Message::ModulatorTargetRemove { .. } => {
                return self.handle_modulators_message(message);
            }
            _ => {}
        }
        self.update_children(&message);
        Task::none()
    }

    fn handle_step_record_note(&mut self, channel: u8, pitch: u8, velocity: u8) -> Task<Message> {
        let piano = match self
            .state
            .read()
            .expect("state lock poisoned")
            .piano
            .as_ref()
        {
            Some(p) => p.clone(),
            None => return Task::none(),
        };
        let track_name = piano.track_idx.clone();
        let clip_idx = piano.clip_index;
        let clip_length = piano.clip_length_samples;
        let insert_idx = piano.notes.len();

        let samples_per_beat = self.transport.samples_per_beat(&self.state);
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        let interval = match self.timing.midi_snap_mode {
            SnapMode::NoSnap | SnapMode::Clips => (samples_per_beat / 4.0).max(1.0) as usize,
            mode => mode
                .interval_samples(samples_per_beat, samples_per_bar)
                .max(1.0) as usize,
        };

        let start_sample = self
            .transport
            .step_recording_cursor_samples
            .clamp(0, clip_length);
        let end_sample = start_sample.saturating_add(interval).min(clip_length);
        if end_sample <= start_sample {
            return Task::none();
        }

        let note = maolan_engine::message::MidiNoteData {
            start_sample,
            length_samples: end_sample.saturating_sub(start_sample),
            pitch,
            velocity,
            channel,
            mpe: Default::default(),
        };

        self.transport.step_recording_cursor_samples = end_sample;

        self.send(Action::InsertMidiNotes {
            track_name,
            clip_index: clip_idx,
            notes: vec![(insert_idx, note)],
        })
    }
}
