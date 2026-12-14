mod audio;
mod collect;
mod dialogs;
mod export;
mod export_session;
mod export_view;
pub(crate) mod field_groups;
mod generate;
mod log;
mod media;
mod midi;
mod peaks;
mod platform;
mod plugin_state;
mod process;
mod session;
mod settings;
mod subscriptions;
mod timing_trace;
pub(crate) mod update;
mod view;
mod zoom;

use crate::{
    clip::rename as clip_rename,
    config,
    consts::gui as gui_consts,
    consts::gui_mod::{
        AUDIO_BIT_DEPTH_OPTIONS, BINS_PER_UPDATE, CHUNK_FRAMES, CLIENT, MAX_PEAK_BINS,
        MAX_RECENT_SESSIONS, STANDARD_EXPORT_SAMPLE_RATES,
    },
    consts::message_lists::{
        EXPORT_BIT_DEPTH_ALL, EXPORT_DITHER_ALL, EXPORT_NORMALIZE_MODE_ALL, EXPORT_RENDER_MODE_ALL,
        PIANO_SCALE_ROOT_ALL, SNAP_MODE_ALL,
    },
    consts::state_ids::METRONOME_TRACK_ID,
    consts::widget_piano::PITCH_MAX,
    consts::{MAX_TEMPO_BPM, MIN_TEMPO_BPM, audio_defaults},
    hw,
    keyboard_shortcuts::{ShortcutAction, ShortcutBindings},
    menu,
    message::{
        BurnBackendOption, DraggedClip, ExportBitDepth, ExportDither, ExportFormat,
        ExportNormalizeMode, ExportRange, ExportRenderMode, GenerateAudioAceStepLmOption,
        GenerateAudioModelOption, GenerateMidiModelOption, Message, PreferencesDeviceOption, Show,
        SnapMode, TrackAutomationTarget,
    },
    platform_caps,
    state::{
        AudioClip, ClipPeaks, KeyMode, LOG_HISTORY_LIMIT, LogEntry, LogLevel, MIDIClip,
        MidiClipPreviewMap, NoteName, PianoControllerPoint, PianoNote, PianoSysExPoint,
        PitchCorrectionData, PitchCorrectionPoint, PluginParameterInfo, State, StateData,
    },
    template_save, toolbar,
    track::add as add_track,
    track_marker, track_rename, track_template_save, workspace,
};
use ebur128::{EbuR128, Mode as LoudnessMode};
use maolan_engine::audio_codec::{
    AudioDither, AudioEncodeFormat, StreamingDecoder, WavBitDepth,
    decode_audio_to_f32_interleaved_sync, probe_audio_file,
};
use maolan_engine::kind::Kind;
use maolan_engine::message::{
    Action, ConnectableConnection, ConnectableRef, Message as EngineMessage, OfflineAutomationLane,
    OfflineAutomationPoint, OfflineAutomationTarget, OfflineBounceStem, OfflineStemOutput,
};
use maolan_engine::midi::mtc::FrameRate;
use maolan_widgets::iced::{
    Color, Length, Size, Task,
    advanced::text::Span,
    widget::{
        Column, button, checkbox, container, pick_list, progress_bar, rich_text, row, scrollable,
        span, text, text_editor, text_input,
    },
};
use maolan_widgets::iced_aw::helpers::color_picker_with_change;
use maolan_widgets::numeric_input::{number_input, number_input_f32};
use maolan_widgets::{
    horizontal_slider::horizontal_slider,
    multi_toggler::{LabelPosition, horizontal_multi_toggler},
};
use midly::{
    Format, Header, MetaMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::{u15, u24, u28},
};
use pitch_detection::detector::{PitchDetector, mcleod::McLeodDetector};
use serde::{Deserialize, Serialize};
use serde_json::Value;
#[allow(unused_imports)]
use serde_json::json;

#[cfg(unix)]
use std::process::Command;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::{self, BufReader, BufWriter},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

use std::sync::RwLock;

/// Per-channel peak-bin min/max accumulators produced by
/// `Maolan::decode_streaming_peak_bins`, plus a parallel buffer tracking
/// which bins have been touched by a decoded sample.
type PeakBins = Vec<Vec<[f32; 2]>>;
type PeakTouchedBins = Vec<Vec<bool>>;

const PEAK_CACHE_ALGORITHM_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PeakCacheMetadata {
    algorithm_version: u32,
    source: String,
    source_size: u64,
    source_modified_ns: u64,
}

pub(crate) use gui_consts::{MIN_CLIP_WIDTH_PX, PREF_DEVICE_AUTO_ID};
pub(crate) use log::{
    LogHighlight, LogHighlightSettings, format_log_entry_for_editor, last_message_status_text,
};
pub(crate) use process::BurnGenerateRequest;
pub(crate) use settings::{
    is_track_template_folder, load_preferences, scan_templates, scan_track_and_folder_templates,
};
#[cfg(test)]
pub(crate) use zoom::visible_bars_to_zoom_slider;
pub(crate) use zoom::{MAX_ZOOM_VISIBLE_BARS, MIN_ZOOM_VISIBLE_BARS, zoom_slider_to_visible_bars};
type TickToSampleFn = dyn Fn(u64) -> usize + Send + Sync;
type MidiTickMap = (Box<TickToSampleFn>, u64, u64);

pub(crate) type TrackFreezeRestore = (Vec<AudioClip>, Vec<MIDIClip>, Option<String>);

#[derive(Debug, Clone)]
pub(crate) struct PendingTrackFreezeBounce {
    rendered_clip_rel: String,
    rendered_length: usize,
    backup_audio: Vec<AudioClip>,
    backup_midi: Vec<MIDIClip>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingAutosaveRecovery {
    session_dir: PathBuf,
    snapshots: Vec<PathBuf>,
    selected_index: usize,
    confirm_armed: bool,
}

struct ExportSessionOptions {
    export_path: PathBuf,
    sample_rate: i32,
    formats: Vec<ExportFormat>,
    render_mode: ExportRenderMode,
    export_range: ExportRange,
    session_range: Option<(usize, usize)>,
    loop_range: Option<(usize, usize)>,
    punch_range: Option<(usize, usize)>,
    selected_hw_out_ports: Vec<usize>,
    realtime_fallback: bool,
    bit_depth: ExportBitDepth,
    dither: ExportDither,
    normalize: bool,
    normalize_target_dbfs: f32,
    normalize_mode: ExportNormalizeMode,
    normalize_target_lufs: f32,
    normalize_true_peak_dbtp: f32,
    normalize_tp_limiter: bool,
    master_limiter: bool,
    master_limiter_ceiling_dbtp: f32,
    state: State,
    session_root: PathBuf,
    selected_tracks: HashSet<String>,
    /// Shared with the response handler, which records the terminal report
    /// of the single multi-stem bounce job.
    stem_bounce_outcome: Arc<std::sync::Mutex<StemBounceOutcome>>,
}

struct ExportWriteRequest<'a> {
    export_path: &'a Path,
    mixed_buffer: &'a [f32],
    sample_rate: i32,
    output_channels: usize,
    bit_depth: ExportBitDepth,
    dither: ExportDither,
    format: ExportFormat,
}

#[derive(Clone)]
struct ExportTrackData {
    name: String,
    level: f32,
    balance: f32,
    muted: bool,
    soloed: bool,
    output_ports: usize,
    is_folder: bool,
    parent_track: Option<String>,
    clips: Vec<crate::state::AudioClip>,
}

fn build_offline_automation_lanes(
    lanes: &[crate::state::TrackAutomationLane],
) -> Vec<OfflineAutomationLane> {
    let mut automation_lanes = Vec::new();
    for lane in lanes.iter().filter(|lane| !lane.points.is_empty()) {
        let target = match &lane.target {
            TrackAutomationTarget::Volume => OfflineAutomationTarget::Volume,
            TrackAutomationTarget::Balance => OfflineAutomationTarget::Balance,
            TrackAutomationTarget::MidiCc { channel, cc } => OfflineAutomationTarget::MidiCc {
                channel: *channel,
                cc: *cc,
            },
            #[cfg(unix)]
            TrackAutomationTarget::Lv2Parameter {
                instance_id,
                index,
                min,
                max,
            } => OfflineAutomationTarget::Lv2Parameter {
                instance_id: *instance_id,
                index: *index,
                min: *min,
                max: *max,
            },
            #[cfg(not(unix))]
            TrackAutomationTarget::Lv2Parameter { .. } => continue,
            TrackAutomationTarget::Vst3Parameter {
                instance_id,
                param_id,
            } => OfflineAutomationTarget::Vst3Parameter {
                instance_id: *instance_id,
                param_id: *param_id,
            },
            #[cfg(target_os = "macos")]
            TrackAutomationTarget::AuParameter {
                instance_id,
                param_index,
            } => OfflineAutomationTarget::AuParameter {
                instance_id: *instance_id,
                param_index: *param_index,
            },
            TrackAutomationTarget::ClapParameter {
                instance_id,
                param_id,
                min,
                max,
            } => OfflineAutomationTarget::ClapParameter {
                instance_id: *instance_id,
                param_id: *param_id,
                min: *min,
                max: *max,
            },
            TrackAutomationTarget::MixOsc { addr, path } => OfflineAutomationTarget::MixOsc {
                addr: addr.clone(),
                path: path.clone(),
            },
        };
        let points = lane
            .points
            .iter()
            .map(|p| OfflineAutomationPoint {
                sample: p.sample,
                value: p.value,
            })
            .collect::<Vec<_>>();
        automation_lanes.push(OfflineAutomationLane {
            target,
            visible: true,
            points,
        });
    }
    automation_lanes
}

#[derive(Debug, Clone)]
pub(crate) struct AppPreferences {
    osc_enabled: bool,
    midi_timecode_enabled: bool,
    midi_timecode_output_enabled: bool,
    midi_clock_enabled: bool,
    midi_clock_output_enabled: bool,
    midi_timecode_frame_rate: FrameRate,
    midi_timecode_offset_seconds: f64,
    waveform_log_scale: bool,
    default_export_sample_rate_hz: u32,
    default_snap_mode: SnapMode,
    default_midi_snap_mode: SnapMode,
    default_audio_bit_depth: usize,
    default_output_device_id: Option<String>,
    default_input_device_id: Option<String>,
    recent_session_paths: Vec<String>,
    shortcut_overrides: ShortcutBindings,
}

impl Default for AppPreferences {
    fn default() -> Self {
        Self {
            osc_enabled: false,
            midi_timecode_enabled: false,
            midi_timecode_output_enabled: false,
            midi_clock_enabled: false,
            midi_clock_output_enabled: false,
            midi_timecode_frame_rate: FrameRate::Fps30,
            midi_timecode_offset_seconds: 0.0,
            waveform_log_scale: true,
            default_export_sample_rate_hz: audio_defaults::SAMPLE_RATE_HZ as u32,
            default_snap_mode: SnapMode::Bar,
            default_midi_snap_mode: SnapMode::Bar,
            default_audio_bit_depth: audio_defaults::BIT_DEPTH,
            default_output_device_id: None,
            default_input_device_id: None,
            recent_session_paths: Vec::new(),
            shortcut_overrides: ShortcutBindings::new(),
        }
    }
}

#[derive(Clone, Copy)]
struct ExportNormalizeParams {
    mode: ExportNormalizeMode,
    target_dbfs: f32,
    target_lufs: f32,
    true_peak_dbtp: f32,
    tp_limiter: bool,
    sample_rate: i32,
    output_channels: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AudioClipKey {
    track_name: String,
    clip_name: String,
    start: usize,
    length: usize,
    offset: usize,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct SessionMediaCleanupReport {
    deleted_files: Vec<String>,
    failed_files: Vec<String>,
    deleted_clips: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct AudioPeakChunkUpdate {
    pub track_name: String,
    pub clip_name: String,
    pub start: usize,
    pub length: usize,
    pub offset: usize,
    pub channels: usize,
    pub target_bins: usize,
    pub bin_start: usize,
    pub peaks: Vec<Vec<[f32; 2]>>,
    pub done: bool,
}

pub(super) static AUDIO_PEAK_UPDATES: LazyLock<Mutex<Vec<AudioPeakChunkUpdate>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AutomationWriteKey {
    Volume,
    Balance,
    MidiCc {
        channel: u8,
        cc: u8,
    },
    Lv2 {
        instance_id: usize,
        index: u32,
    },
    Vst3 {
        instance_id: usize,
        param_id: u32,
    },
    #[cfg(target_os = "macos")]
    Au {
        instance_id: usize,
        param_index: u32,
    },
    Clap {
        instance_id: usize,
        param_id: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimingSelectionLane {
    Tempo,
    TimeSignature,
}

#[derive(Debug, Clone)]
pub(crate) struct TouchAutomationOverride {
    value: f32,
    updated_at: Instant,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TrackAutomationRuntime {
    level_db: Option<f32>,
    balance: Option<f32>,
    midi_cc: HashMap<(u8, u8), u8>,
    #[cfg(unix)]
    lv2_params: HashMap<(usize, u32), f32>,
    vst3_params: HashMap<(usize, u32), f32>,
    #[cfg(target_os = "macos")]
    au_params: HashMap<(usize, u32), f32>,
    clap_params: HashMap<(usize, u32), f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PluginInstanceRef {
    Track {
        track_name: String,
        instance_id: usize,
    },
    Clip {
        track_name: String,
        clip_idx: usize,
        instance_id: usize,
    },
}

#[derive(Clone, Debug)]
struct AudioEditorClipContext {
    track_name: String,
    clip_idx: usize,
}

#[derive(Debug)]
pub(crate) struct CollectToSessionOperation {
    session_root: PathBuf,
    data_dir: PathBuf,
    pending_clap_refs: HashSet<PluginInstanceRef>,
    pending_state_refs: HashSet<PluginInstanceRef>,
    copied_files: HashMap<PathBuf, String>,
    groove_count: usize,
    finish: CollectResourceFinish,
}

#[derive(Debug)]
pub(crate) enum CollectResourceFinish {
    SaveSession,
    SaveTrackTemplate { track_name: String, path: String },
}

#[derive(Debug)]
pub(crate) struct MeterStopDecay {
    started_at: Instant,
    hw_out_db: Vec<f32>,
    track_meters: Vec<(String, Vec<f32>)>,
}

#[derive(Clone, Debug)]
pub(crate) struct PendingNativeUiFallback {
    track_name: String,
    clip_idx: Option<usize>,
    instance_id: usize,
    format: String,
    plugin_id: String,
}

use field_groups::{
    AutomationRuntimeState, DragState, GenerateState, PendingOpsState, PluginParamState,
    PluginScanState, RecordingPreviewState, SessionOpsState, StemBounceOutcome, TimingState,
    TransferState, TransportUiState, UiState,
};

pub struct Maolan {
    pub transport: TransportUiState,
    pub drag: DragState,
    pub pending: PendingOpsState,
    pub automation: AutomationRuntimeState,
    pub plugin_scan: PluginScanState,
    pub transfer: TransferState,
    pub generate: GenerateState,
    pub ui: UiState,
    pub rec: RecordingPreviewState,
    pub timing: TimingState,
    pub session_ops: SessionOpsState,
    pub plugin_params: PluginParamState,
    menu: menu::Menu,
    size: Size,
    state: State,
    toolbar: toolbar::Toolbar,
    track: Option<String>,
    workspace: workspace::Workspace,
    hw: hw::HW,
    modal: Option<Show>,
    add_track: add_track::AddTrackView,
    apply_template: crate::apply_template::ApplyTemplateView,
    clip_rename: clip_rename::ClipRenameView,
    clip_groove: crate::clip::groove::ClipGrooveView,
    track_rename: track_rename::TrackRenameView,
    scene_rename: crate::session_view::rename::SceneRenameView,
    track_marker: track_marker::MarkerView,
    modulator_target_dialog: crate::modulator_target_dialog::ModulatorTargetDialogView,
    track_template_save: track_template_save::TrackTemplateSaveView,
    template_save: template_save::TemplateSaveView,
    session_dir: Option<PathBuf>,
    session_branch: String,
    shortcut_overrides: ShortcutBindings,
    pub modulators: Vec<crate::state::Modulator>,
    pub selected_modulator_id: Option<usize>,
    audio_editor: maolan_editor::app::EditApp,
    audio_editor_clip: Option<AudioEditorClipContext>,
    hw_mixer: mixosc::app::MixOscApp,
    mixer_level_edit_track: Option<String>,
    mixer_level_edit_input: String,
    waveform_log_scale: bool,
    prefs_osc_enabled: bool,
    prefs_midi_timecode_master: Option<bool>,
    prefs_midi_clock_master: Option<bool>,
    prefs_midi_timecode_frame_rate: FrameRate,
    prefs_midi_timecode_offset_input: String,
    prefs_export_sample_rate_hz: u32,
    prefs_snap_mode: SnapMode,
    prefs_midi_snap_mode: SnapMode,
    prefs_audio_bit_depth: usize,
    prefs_default_output_device_id: Option<String>,
    prefs_default_input_device_id: Option<String>,
}

impl Default for Maolan {
    fn default() -> Self {
        let prefs = load_preferences();
        let mut state_data = StateData {
            available_templates: scan_templates(),
            ..StateData::default()
        };
        Self::apply_preferred_devices_to_state(&mut state_data, &prefs);
        let state = Arc::new(RwLock::new(state_data));
        if tokio::runtime::Handle::try_current().is_ok() {
            let _ = CLIENT
                .sender
                .blocking_send(EngineMessage::Request(Action::SetOscEnabled(
                    prefs.osc_enabled,
                )));
            let _ = CLIENT.sender.blocking_send(EngineMessage::Request(
                Action::SetMidiTimecodeEnabled(prefs.midi_timecode_enabled),
            ));
            let _ =
                CLIENT
                    .sender
                    .blocking_send(EngineMessage::Request(Action::SetMidiTimecodeOffset(
                        prefs.midi_timecode_offset_seconds,
                    )));
            let _ = CLIENT.sender.blocking_send(EngineMessage::Request(
                Action::SetMidiTimecodeOutput {
                    enabled: prefs.midi_timecode_output_enabled,
                    frame_rate: prefs.midi_timecode_frame_rate,
                },
            ));
            let _ =
                CLIENT
                    .sender
                    .blocking_send(EngineMessage::Request(Action::SetMidiClockEnabled(
                        prefs.midi_clock_enabled,
                    )));
            let _ =
                CLIENT
                    .sender
                    .blocking_send(EngineMessage::Request(Action::SetMidiClockOutput(
                        prefs.midi_clock_output_enabled,
                    )));
        }
        let mut menu = menu::Menu::default();
        menu.update_templates(scan_templates());
        menu.update_recent_sessions(Self::normalize_recent_session_paths(
            prefs.recent_session_paths.clone(),
        ));
        Self {
            drag: DragState::default(),
            menu,
            size: Size::new(0.0, 0.0),
            state: state.clone(),
            toolbar: toolbar::Toolbar::new(),
            track: None,
            workspace: workspace::Workspace::new(state.clone()),
            hw: hw::HW::new(state.clone()),
            modal: None,
            add_track: add_track::AddTrackView::default(),
            apply_template: crate::apply_template::ApplyTemplateView::new(state.clone()),
            clip_rename: clip_rename::ClipRenameView::new(state.clone()),
            clip_groove: crate::clip::groove::ClipGrooveView::new(state.clone()),
            track_rename: track_rename::TrackRenameView::new(state.clone()),
            scene_rename: crate::session_view::rename::SceneRenameView::new(state.clone()),
            track_marker: track_marker::MarkerView::new(state.clone()),
            modulator_target_dialog: crate::modulator_target_dialog::ModulatorTargetDialogView::new(
                state.clone(),
            ),
            track_template_save: track_template_save::TrackTemplateSaveView::new(state.clone()),
            template_save: template_save::TemplateSaveView::new(state.clone()),
            transport: TransportUiState::default(),
            pending: PendingOpsState::default(),
            automation: AutomationRuntimeState::default(),
            plugin_scan: PluginScanState::default(),
            session_dir: None,
            session_branch: "main".to_string(),
            transfer: TransferState {
                export_sample_rate_hz: prefs.default_export_sample_rate_hz,
                ..Default::default()
            },
            generate: GenerateState::default(),
            ui: UiState::default(),
            rec: RecordingPreviewState::default(),
            timing: TimingState {
                snap_mode: prefs.default_snap_mode,
                midi_snap_mode: prefs.default_midi_snap_mode,
                ..Default::default()
            },
            session_ops: SessionOpsState::default(),
            plugin_params: PluginParamState::default(),
            shortcut_overrides: prefs.shortcut_overrides,
            modulators: vec![],
            selected_modulator_id: None,
            audio_editor: maolan_editor::app::EditApp::default(),
            audio_editor_clip: None,
            hw_mixer: mixosc::app::MixOscApp::default(),
            mixer_level_edit_track: None,
            mixer_level_edit_input: String::new(),
            waveform_log_scale: prefs.waveform_log_scale,
            prefs_osc_enabled: prefs.osc_enabled,
            prefs_midi_timecode_master: if prefs.midi_timecode_output_enabled {
                Some(true)
            } else {
                prefs.midi_timecode_enabled.then_some(false)
            },
            prefs_midi_clock_master: if prefs.midi_clock_output_enabled {
                Some(true)
            } else {
                prefs.midi_clock_enabled.then_some(false)
            },
            prefs_midi_timecode_frame_rate: prefs.midi_timecode_frame_rate,
            prefs_midi_timecode_offset_input: prefs.midi_timecode_offset_seconds.to_string(),
            prefs_export_sample_rate_hz: prefs.default_export_sample_rate_hz,
            prefs_snap_mode: prefs.default_snap_mode,
            prefs_midi_snap_mode: prefs.default_midi_snap_mode,
            prefs_audio_bit_depth: prefs.default_audio_bit_depth,
            prefs_default_output_device_id: prefs.default_output_device_id,
            prefs_default_input_device_id: prefs.default_input_device_id,
        }
    }
}

impl Maolan {
    pub fn new() -> (Self, maolan_widgets::iced::Task<Message>) {
        let mut app = Self::default();
        let (audio_editor, audio_editor_task) = maolan_editor::app::new();
        let (hw_mixer, hw_task) = mixosc::app::new();
        app.audio_editor = audio_editor;
        app.hw_mixer = hw_mixer;
        (
            app,
            maolan_widgets::iced::Task::batch(vec![
                audio_editor_task.map(Message::AudioEditor),
                hw_task.map(Message::HwMixer),
            ]),
        )
    }

    fn push_log_entry(state: &mut StateData, level: LogLevel, message: String) {
        state.message = message.clone();
        state.log_entries.push(LogEntry { level, message });
        if state.log_entries.len() > LOG_HISTORY_LIMIT {
            let drop_count = state.log_entries.len() - LOG_HISTORY_LIMIT;
            state.log_entries.drain(0..drop_count);
        }
    }

    fn sync_message_log_from_state(&mut self) {
        let mut state = self.state.write().expect("state lock poisoned");
        let needs_append = state
            .log_entries
            .last()
            .map(|entry| entry.message.as_str() != state.message.as_str())
            .unwrap_or(true);
        if needs_append {
            let message = state.message.clone();
            Self::push_log_entry(&mut state, LogLevel::Info, message);
            drop(state);
            self.ui.refresh_log_viewer_content(&self.state);
        }
    }

    fn info(&mut self, message: impl Into<String>) {
        let message = message.into();
        let mut state = self.state.write().expect("state lock poisoned");
        Self::push_log_entry(&mut state, LogLevel::Info, message);
        drop(state);
        self.ui.refresh_log_viewer_content(&self.state);
    }

    fn warning(&mut self, message: impl Into<String>) {
        let message = message.into();
        let mut state = self.state.write().expect("state lock poisoned");
        Self::push_log_entry(&mut state, LogLevel::Warning, message);
        drop(state);
        self.ui.refresh_log_viewer_content(&self.state);
    }

    fn error(&mut self, message: impl Into<String>) {
        let message = message.into();
        let mut state = self.state.write().expect("state lock poisoned");
        Self::push_log_entry(&mut state, LogLevel::Error, message);
        drop(state);
        self.ui.refresh_log_viewer_content(&self.state);
    }

    fn plugin_graph_title(state: &StateData) -> String {
        if let Some(target) = state.plugin_graph_clip.as_ref() {
            if let Some(track) = state
                .tracks
                .iter()
                .find(|track| track.name == target.track_name)
                && let Some(clip) = track.audio.clips.get(target.clip_idx)
            {
                return format!("Clip Plugins: {} / {}", target.track_name, clip.name);
            }
            return format!(
                "Clip Plugins: {} / clip {}",
                target.track_name, target.clip_idx
            );
        }
        format!(
            "Track Plugins: {}",
            state
                .plugin_graph_track
                .clone()
                .unwrap_or_else(|| "(no track)".to_string())
        )
    }

    fn normalize_recent_session_paths(paths: Vec<String>) -> Vec<String> {
        let mut normalized = Vec::new();
        let mut seen = HashSet::new();
        for path in paths {
            let trimmed = path.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen.insert(trimmed.to_string()) {
                normalized.push(trimmed.to_string());
            }
            if normalized.len() >= MAX_RECENT_SESSIONS {
                break;
            }
        }
        normalized
    }

    fn remember_recent_session_path(&mut self, path: &Path) {
        let current = path.to_string_lossy().to_string();
        if current.trim().is_empty() {
            return;
        }
        let mut cfg = config::Config::load().unwrap_or_default();
        let mut recent = vec![current.clone()];
        recent.extend(
            cfg.recent_session_paths
                .into_iter()
                .filter(|p| p != &current),
        );
        let recent = Self::normalize_recent_session_paths(recent);
        cfg.recent_session_paths = recent.clone();
        if let Err(_err) = cfg.save() {}
        self.menu.update_recent_sessions(recent);
    }

    fn forget_recent_session_path(&mut self, path: &Path) {
        let target = path.to_string_lossy().to_string();
        if target.trim().is_empty() {
            return;
        }
        let mut cfg = config::Config::load().unwrap_or_default();
        let recent: Vec<String> = cfg
            .recent_session_paths
            .into_iter()
            .filter(|p| p != &target)
            .collect();
        let recent = Self::normalize_recent_session_paths(recent);
        cfg.recent_session_paths = recent.clone();
        if let Err(_err) = cfg.save() {}
        self.menu.update_recent_sessions(recent);
    }

    fn session_display_name_from_path(path: &Path) -> Option<String> {
        let mut display_path = path;
        if let Some(parent) = path.parent()
            && parent
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == "snapshots")
            && parent
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|n| n == ".maolan_autosave")
            && let Some(session_root) = parent.parent().and_then(Path::parent)
        {
            display_path = session_root;
        }
        display_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .filter(|name| !name.is_empty())
    }

    pub fn title(&self) -> String {
        let session = self
            .session_dir
            .as_ref()
            .and_then(|path| Self::session_display_name_from_path(path))
            .unwrap_or_else(|| "<New>".to_string());
        let dirty_suffix = if self.session_ops.is_dirty() {
            " *"
        } else {
            ""
        };
        format!("Maolan: {session}{dirty_suffix}")
    }

    fn create_empty_midi_clip_file(
        &self,
        track_name: &str,
        session_root: &Path,
    ) -> std::io::Result<String> {
        fs::create_dir_all(session_root.join("midi"))?;
        let stem = format!("{}_clip", Self::sanitize_peak_file_component(track_name));
        let rel = Self::unique_import_rel_path(session_root, "midi", &stem, "mid")?;
        let path = session_root.join(&rel);
        let events = vec![
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(500_000))),
            },
            TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            },
        ];
        let smf = Smf {
            header: Header::new(Format::SingleTrack, Timing::Metrical(u15::new(480))),
            tracks: vec![events],
        };
        let mut file = File::create(&path)?;
        smf.write_std(&mut file)
            .map_err(|e| io::Error::other(format!("Failed to write '{}': {e}", path.display())))?;
        Ok(rel)
    }

    fn tracks_width_px(&self) -> f32 {
        match self.state.read().expect("state lock poisoned").tracks_width {
            Length::Fixed(v) => v,
            _ => 200.0,
        }
    }

    fn editor_width_px(&self) -> f32 {
        (self.size.width - self.tracks_width_px() - 3.0).max(1.0)
    }

    fn pixels_per_sample(&self) -> f32 {
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        let total_samples = samples_per_bar * self.ui.zoom_visible_bars;
        if total_samples <= 0.0 {
            return 1.0;
        }
        self.editor_width_px() / total_samples
    }

    fn editor_visible_samples(&self) -> f32 {
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        (samples_per_bar * self.ui.zoom_visible_bars).max(1.0)
    }

    fn editor_timeline_samples(&self) -> f32 {
        self.transport
            .editor_timeline_samples(&self.state, self.editor_visible_samples())
    }

    fn editor_max_scroll_samples(&self) -> f32 {
        (self.editor_timeline_samples() - self.editor_visible_samples()).max(0.0)
    }

    fn editor_scroll_relative_x(&self) -> f32 {
        let max_scroll = self.editor_max_scroll_samples();
        if max_scroll <= 0.0 {
            0.0
        } else {
            (self.ui.editor_scroll_origin_samples / max_scroll).clamp(0.0, 1.0)
        }
    }

    fn beat_pixels(&self) -> f32 {
        (self.transport.samples_per_beat(&self.state) * self.pixels_per_sample()).max(0.01)
    }

    fn start_recording_preview(&mut self) {
        let sample = self.transport.transport_samples.max(0.0) as usize;
        self.rec.recording_preview_start_sample = Some(sample);
        self.rec.recording_preview_sample = Some(sample);
        self.rec.recording_preview_peaks.clear();
    }

    fn recording_preview_bounds(&self) -> Option<(usize, usize)> {
        let start = self.rec.recording_preview_start_sample?;
        let current = self.rec.recording_preview_sample?;
        let (mut preview_start, mut preview_end) = if current > start {
            (start, current)
        } else {
            return None;
        };
        if self.transport.punch_enabled
            && let Some((punch_start, punch_end)) = self.transport.punch_range_samples
            && punch_end > punch_start
        {
            preview_start = preview_start.max(punch_start);
            preview_end = preview_end.min(punch_end);
        }
        if preview_end > preview_start {
            Some((preview_start, preview_end))
        } else {
            None
        }
    }

    fn send(&self, action: Action) -> Task<Message> {
        self.send_engine_action(self.action_with_clip_identity_fork(action))
    }

    /// Send an action that was already passed through the clip-identity
    /// fork, without forking again. Used for grouped gestures whose inner
    /// actions were forked individually before wrapping.
    fn send_engine_action(&self, action: Action) -> Task<Message> {
        tracing::info!("GUI sending request: {:?}", std::mem::discriminant(&action));
        Task::perform(
            async move { CLIENT.send(EngineMessage::Request(action)).await },
            |result| match result {
                Ok(_) => Message::SendMessageFinished(Ok(())),
                Err(_) => Message::Response(Err("Channel closed".to_string())),
            },
        )
    }

    fn send_modulators_to_engine(&self) -> Task<Message> {
        let engine_modulators: Vec<maolan_engine::modulator::Modulator> =
            self.modulators.iter().map(Into::into).collect();
        self.send(Action::SetModulators(engine_modulators))
    }

    fn track_automation_lanes_action(&self, track_name: &str) -> Option<Action> {
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|t| t.name == track_name)?;
        let lanes = serde_json::to_value(&track.automation_lanes).unwrap_or_default();
        let mode = track.automation_mode.into();
        Some(Action::SetTrackAutomationLanes {
            track_name: track_name.to_string(),
            lanes,
            mode,
        })
    }

    fn send_track_automation_lanes(&self, track_name: &str) -> Task<Message> {
        self.track_automation_lanes_action(track_name)
            .map(|action| self.send(action))
            .unwrap_or(Task::none())
    }

    fn update_children(&mut self, message: &Message) {
        self.menu.update(message);
        self.toolbar.update(message);
        self.workspace.update(message);
        self.add_track.update(message);
        self.apply_template.update(message);
        self.clip_rename.update(message);
        self.track_rename.update(message);
        self.scene_rename.update(message);
        self.track_marker.update(message);
    }
}

#[cfg(test)]
pub(crate) mod tests;
