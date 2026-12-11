pub(crate) mod field_groups;
mod platform;
mod session;
mod subscriptions;
mod timing_trace;
pub(crate) mod update;
mod view;

use crate::{
    add_track, clip_rename, config,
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
    template_save, toolbar, track_marker, track_rename, track_template_save, workspace,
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
        Column, button, checkbox, column, container, pick_list, progress_bar, rich_text, row,
        scrollable, span, text, text_editor, text_input,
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
type TickToSampleFn = dyn Fn(u64) -> usize + Send + Sync;
type MidiTickMap = (Box<TickToSampleFn>, u64, u64);

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct LogHighlightSettings {
    lines: Vec<Vec<(Range<usize>, LogHighlight)>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct LogHighlight {
    color: Color,
}

fn format_log_entry_for_editor(entry: &LogEntry) -> (String, Vec<(Range<usize>, LogHighlight)>) {
    let prefix = format!("[{}] ", entry.level);
    let mut line = prefix.clone();
    let mut highlights = vec![(
        0..prefix.len(),
        LogHighlight {
            color: log_level_color(entry.level),
        },
    )];

    let (message, message_highlights) = strip_ansi_and_collect_highlights(&entry.message);
    let message_offset = line.len();
    line.push_str(&message);
    highlights.extend(message_highlights.into_iter().map(|(range, highlight)| {
        (
            range.start + message_offset..range.end + message_offset,
            highlight,
        )
    }));

    (line, highlights)
}

fn last_message_status_text(message: &str) -> maolan_widgets::iced::Element<'static, Message> {
    rich_text(ansi_status_spans("Last message: ", message))
        .width(Length::Fill)
        .into()
}

fn ansi_status_spans(
    prefix: &'static str,
    message: &str,
) -> Vec<Span<'static, (), maolan_widgets::iced::Font>> {
    let (text, highlights) = strip_ansi_and_collect_highlights(message);
    let mut spans = Vec::with_capacity(highlights.len().saturating_mul(2).saturating_add(1));
    spans.push(span(prefix.to_string()));

    let mut cursor = 0;
    for (range, highlight) in highlights {
        if cursor < range.start {
            spans.push(span(text[cursor..range.start].to_string()));
        }
        spans.push(span(text[range.clone()].to_string()).color(highlight.color));
        cursor = range.end;
    }

    if cursor < text.len() {
        spans.push(span(text[cursor..].to_string()));
    }

    spans
}

fn strip_ansi_and_collect_highlights(message: &str) -> (String, Vec<(Range<usize>, LogHighlight)>) {
    let mut text = String::with_capacity(message.len());
    let mut highlights = Vec::new();
    let mut current_color = None;
    let mut bold = false;
    let mut segment_start = None;
    let bytes = message.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == 0x1b && bytes.get(index + 1) == Some(&b'[') {
            flush_log_highlight(
                &mut highlights,
                &mut segment_start,
                text.len(),
                current_color,
            );
            index += 2;
            let sequence_start = index;
            while index < bytes.len() && bytes[index] != b'm' {
                index += 1;
            }
            if index < bytes.len() {
                apply_sgr_codes(
                    &message[sequence_start..index],
                    &mut current_color,
                    &mut bold,
                );
                index += 1;
                continue;
            }

            text.push_str(&message[sequence_start.saturating_sub(2)..]);
            break;
        }

        if let Some(ch) = message[index..].chars().next() {
            if current_color.is_some() && segment_start.is_none() {
                segment_start = Some(text.len());
            }
            text.push(ch);
            index += ch.len_utf8();
        } else {
            break;
        }
    }

    flush_log_highlight(
        &mut highlights,
        &mut segment_start,
        text.len(),
        current_color,
    );

    (text, highlights)
}

fn flush_log_highlight(
    highlights: &mut Vec<(Range<usize>, LogHighlight)>,
    segment_start: &mut Option<usize>,
    segment_end: usize,
    current_color: Option<Color>,
) {
    if let (Some(start), Some(color)) = (segment_start.take(), current_color)
        && start < segment_end
    {
        highlights.push((start..segment_end, LogHighlight { color }));
    }
}

fn apply_sgr_codes(codes: &str, current_color: &mut Option<Color>, bold: &mut bool) {
    if codes.is_empty() {
        *current_color = None;
        *bold = false;
        return;
    }

    let mut selected_color = None;
    for code in codes.split(';').filter_map(|code| code.parse::<u16>().ok()) {
        match code {
            0 => {
                *current_color = None;
                *bold = false;
                selected_color = None;
            }
            1 => *bold = true,
            22 => *bold = false,
            30..=37 => selected_color = Some((code - 30, false)),
            39 => {
                *current_color = None;
                selected_color = None;
            }
            90..=97 => selected_color = Some((code - 90, true)),
            _ => {}
        }
    }

    if let Some((index, bright)) = selected_color {
        *current_color = ansi_color(index, bright || *bold);
    }
}

fn ansi_color(index: u16, bright: bool) -> Option<Color> {
    let (r, g, b) = match (index, bright) {
        (0, false) => (96, 96, 96),
        (1, false) => (205, 84, 84),
        (2, false) => (88, 166, 95),
        (3, false) => (205, 168, 80),
        (4, false) => (98, 148, 206),
        (5, false) => (176, 117, 197),
        (6, false) => (77, 178, 188),
        (7, false) => (210, 210, 210),
        (0, true) => (142, 142, 142),
        (1, true) => (245, 108, 108),
        (2, true) => (116, 210, 126),
        (3, true) => (244, 202, 99),
        (4, true) => (123, 176, 245),
        (5, true) => (211, 146, 235),
        (6, true) => (101, 219, 229),
        (7, true) => (242, 242, 242),
        _ => return None,
    };
    Some(Color::from_rgb8(r, g, b))
}

fn log_level_color(level: LogLevel) -> Color {
    match level {
        LogLevel::Info => Color::from_rgb8(123, 176, 245),
        LogLevel::Warning => Color::from_rgb8(244, 202, 99),
        LogLevel::Error => Color::from_rgb8(245, 108, 108),
    }
}

#[cfg(unix)]
const MAOLAN_BURN_SOCKETPAIR_ENV: &str = "MAOLAN_BURN_SOCKETPAIR";
#[derive(Debug, Clone, Serialize)]
struct BurnGenerateRequest {
    model: GenerateAudioModelOption,
    prompt: String,
    output_path: PathBuf,
    tags: Option<String>,
    backend: BurnBackendOption,
    #[serde(skip_serializing_if = "Option::is_none")]
    acestep_lm: Option<GenerateAudioAceStepLmOption>,
    cfg_scale: f32,
    ode_steps: usize,
    length: usize,
    bpm: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key_scale: Option<String>,
    time_signature: Option<String>,
}

#[cfg(unix)]
struct BurnProcessHandle {
    socket: std::os::unix::net::UnixStream,
    stderr_log: Arc<Mutex<Vec<String>>>,
    exit_status: Arc<Mutex<Option<std::process::ExitStatus>>>,
}

type PianoParseResult = (
    Vec<PianoNote>,
    Vec<PianoControllerPoint>,
    Vec<PianoSysExPoint>,
    usize,
);
pub(crate) type TrackFreezeRestore = (Vec<AudioClip>, Vec<MIDIClip>, Option<String>);

pub(crate) const MIN_ZOOM_VISIBLE_BARS: f32 = 0.25;
pub(crate) const MAX_ZOOM_VISIBLE_BARS: f32 = 256.0;

pub(crate) fn zoom_slider_to_visible_bars(position: f32) -> f32 {
    let clamped = position.clamp(0.0, 1.0);
    let min = MIN_ZOOM_VISIBLE_BARS.log2();
    let max = MAX_ZOOM_VISIBLE_BARS.log2();
    2.0_f32.powf(min + (max - min) * clamped)
}

#[cfg(test)]
pub(crate) fn visible_bars_to_zoom_slider(visible_bars: f32) -> f32 {
    let clamped = visible_bars.clamp(MIN_ZOOM_VISIBLE_BARS, MAX_ZOOM_VISIBLE_BARS);
    let min = MIN_ZOOM_VISIBLE_BARS.log2();
    let max = MAX_ZOOM_VISIBLE_BARS.log2();
    ((clamped.log2() - min) / (max - min)).clamp(0.0, 1.0)
}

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
struct AppPreferences {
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
    clip_groove: crate::clip_groove::ClipGrooveView,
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

fn load_preferences() -> AppPreferences {
    let cfg = config::Config::load().unwrap_or_default();
    AppPreferences {
        osc_enabled: cfg.osc_enabled,
        midi_timecode_enabled: cfg.midi_timecode_enabled,
        midi_timecode_output_enabled: cfg.midi_timecode_output_enabled,
        midi_clock_enabled: cfg.midi_clock_enabled,
        midi_clock_output_enabled: cfg.midi_clock_output_enabled,
        midi_timecode_frame_rate: cfg.midi_timecode_frame_rate,
        midi_timecode_offset_seconds: cfg.midi_timecode_offset_seconds,
        waveform_log_scale: cfg.waveform_log_scale,
        default_export_sample_rate_hz: cfg.default_export_sample_rate_hz,
        default_snap_mode: cfg.default_snap_mode,
        default_midi_snap_mode: cfg.default_midi_snap_mode,
        default_audio_bit_depth: cfg.default_audio_bit_depth,
        default_output_device_id: cfg.default_output_device_id,
        default_input_device_id: cfg.default_input_device_id,
        recent_session_paths: cfg.recent_session_paths,
        shortcut_overrides: cfg.shortcut_overrides,
    }
}

fn scan_templates() -> Vec<String> {
    let templates_dir = crate::config::daw_config_dir()
        .map(|dir| dir.join("session_templates"))
        .unwrap_or_default();

    let Ok(entries) = std::fs::read_dir(&templates_dir) else {
        return vec![];
    };

    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_dir() && path.join("main.json").is_file() {
                path.file_name()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect()
}

fn scan_track_templates() -> Vec<String> {
    let templates_dir = crate::config::daw_config_dir()
        .map(|dir| dir.join("track_templates"))
        .unwrap_or_default();

    let Ok(entries) = std::fs::read_dir(&templates_dir) else {
        return vec![];
    };

    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_dir() && path.join("track.json").is_file() {
                path.file_name()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn is_track_template_folder(template_name: &str) -> bool {
    let path = crate::config::daw_config_dir()
        .map(|dir| {
            dir.join("track_templates")
                .join(template_name)
                .join("track.json")
        })
        .unwrap_or_default();
    let Ok(file) = std::fs::File::open(&path) else {
        return false;
    };
    let reader = std::io::BufReader::new(file);
    let Ok(json): Result<serde_json::Value, _> = serde_json::from_reader(reader) else {
        return false;
    };
    json.get("track")
        .and_then(|t| t.get("is_folder"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub(crate) fn scan_track_and_folder_templates() -> (Vec<String>, Vec<String>) {
    let all = scan_track_templates();
    let mut track_templates = Vec::new();
    let mut folder_templates = Vec::new();
    for name in all {
        if is_track_template_folder(&name) {
            folder_templates.push(name);
        } else {
            track_templates.push(name);
        }
    }
    (track_templates, folder_templates)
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
            clip_groove: crate::clip_groove::ClipGrooveView::new(state.clone()),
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

    #[cfg(unix)]
    fn maolan_workspace_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
    }

    #[cfg(unix)]
    fn resolve_maolan_burn_binary_path(
        current_exe: Option<&Path>,
        _workspace_root: &Path,
    ) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(current_exe) = current_exe
            && let Some(parent) = current_exe.parent()
        {
            candidates.push(parent.join("maolan-generate"));
        }
        candidates.into_iter().find(|path| path.exists())
    }

    #[cfg(unix)]
    fn maolan_burn_command() -> Command {
        let workspace_root = Self::maolan_workspace_root();

        if let Some(path) = Self::resolve_maolan_burn_binary_path(
            std::env::current_exe().ok().as_deref(),
            &workspace_root,
        ) {
            return Command::new(path);
        }
        Command::new("maolan-generate")
    }

    #[cfg(unix)]
    fn resolve_maolan_vocal_binary_path(current_exe: Option<&Path>) -> Option<PathBuf> {
        let mut candidates = Vec::new();
        if let Some(current_exe) = current_exe
            && let Some(parent) = current_exe.parent()
        {
            candidates.push(parent.join("maolan-vocal"));
        }
        candidates.into_iter().find(|path| path.exists())
    }

    #[cfg(unix)]
    fn maolan_vocal_command() -> Command {
        if let Some(path) =
            Self::resolve_maolan_vocal_binary_path(std::env::current_exe().ok().as_deref())
        {
            return Command::new(path);
        }
        Command::new("maolan-vocal")
    }

    #[cfg(unix)]
    fn write_ipc_message<T: Serialize>(
        writer: &mut impl std::io::Write,
        value: &T,
    ) -> Result<(), String> {
        let payload =
            serde_json::to_vec(value).map_err(|e| format!("Failed to encode IPC request: {e}"))?;
        let len = u64::try_from(payload.len()).map_err(|_| "IPC payload too large".to_string())?;
        writer
            .write_all(&len.to_le_bytes())
            .map_err(|e| format!("Failed to write IPC request length: {e}"))?;
        writer
            .write_all(&payload)
            .map_err(|e| format!("Failed to write IPC request payload: {e}"))?;
        writer
            .flush()
            .map_err(|e| format!("Failed to flush IPC request: {e}"))?;
        Ok(())
    }

    #[cfg(unix)]
    fn read_ipc_payload(reader: &mut impl std::io::Read) -> Result<Vec<u8>, String> {
        let mut len_bytes = [0_u8; 8];
        reader
            .read_exact(&mut len_bytes)
            .map_err(|e| format!("Failed to read IPC response length: {e}"))?;
        let len = usize::try_from(u64::from_le_bytes(len_bytes))
            .map_err(|_| "IPC response too large".to_string())?;
        let mut payload = vec![0_u8; len];
        reader
            .read_exact(&mut payload)
            .map_err(|e| format!("Failed to read IPC response payload: {e}"))?;
        Ok(payload)
    }

    #[cfg(unix)]
    fn spawn_generate_process<T: serde::Serialize>(
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        Self::spawn_burn_process(Self::maolan_burn_command(), request)
    }

    #[cfg(unix)]
    fn spawn_vocal_process<T: serde::Serialize>(
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        Self::spawn_burn_process(Self::maolan_vocal_command(), request)
    }

    #[cfg(unix)]
    fn spawn_burn_process<T: serde::Serialize>(
        mut command: Command,
        request: &T,
    ) -> Result<(u32, BurnProcessHandle), String> {
        use std::io::{BufRead, BufReader};
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        use std::process::Stdio;

        let (mut parent, child) =
            UnixStream::pair().map_err(|e| format!("Failed to create socketpair: {e}"))?;

        let child_read = child
            .try_clone()
            .map_err(|e| format!("Failed to clone child socket: {e}"))?;
        let worker_name = command.get_program().to_string_lossy().into_owned();
        command.env(MAOLAN_BURN_SOCKETPAIR_ENV, "1");
        let mut process = command
            .stdin(Stdio::from(OwnedFd::from(child_read)))
            .stdout(Stdio::from(OwnedFd::from(child)))
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Failed to launch {worker_name}: {e}"))?;
        let pid = process.id();

        let stderr_log = Arc::new(Mutex::new(Vec::<String>::new()));
        let exit_status = Arc::new(Mutex::new(None));

        let stderr_log_bg = stderr_log.clone();
        let exit_status_bg = exit_status.clone();
        std::thread::spawn(move || {
            if let Some(stderr) = process.stderr.take() {
                let reader = BufReader::new(stderr);
                for line in reader.lines() {
                    match line {
                        Ok(line) => {
                            if let Ok(mut log) = stderr_log_bg.lock() {
                                log.push(line);
                                if log.len() > 64 {
                                    let drop_count = log.len() - 64;
                                    log.drain(0..drop_count);
                                }
                            }
                        }
                        Err(_err) => {
                            break;
                        }
                    }
                }
            }
            let status = process.wait().ok();
            if let Ok(mut slot) = exit_status_bg.lock() {
                *slot = status;
            }
        });

        Self::write_ipc_message(&mut parent, request)?;

        Ok((
            pid,
            BurnProcessHandle {
                socket: parent,
                stderr_log,
                exit_status,
            },
        ))
    }

    #[cfg(unix)]
    fn communicate_with_generate_process<F>(
        mut process: BurnProcessHandle,
        mut progress_callback: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, f32, &str),
    {
        use maolan_generate::GenerateError;
        use maolan_generate::GenerateProgress;
        use maolan_generate::GenerateResponseHeader;

        let header: GenerateResponseHeader;
        loop {
            let payload = match Self::read_ipc_payload(&mut process.socket) {
                Ok(payload) => payload,
                Err(err) => {
                    let stderr_tail = process
                        .stderr_log
                        .lock()
                        .ok()
                        .map(|log| log.join("\n"))
                        .unwrap_or_default();
                    let exit_status = process
                        .exit_status
                        .lock()
                        .ok()
                        .and_then(|status| *status)
                        .map(|status| status.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    let stderr_suffix = if stderr_tail.trim().is_empty() {
                        String::new()
                    } else {
                        format!("\nChild stderr:\n{stderr_tail}")
                    };
                    return Err(format!(
                        "{err}\nmaolan-generate exited before completing IPC (status: {exit_status}){stderr_suffix}"
                    ));
                }
            };

            match serde_json::from_slice::<GenerateProgress>(&payload) {
                Ok(progress) => {
                    progress_callback(&progress.phase, progress.progress, &progress.operation);
                    continue;
                }
                Err(_) => {
                    if let Ok(error) = serde_json::from_slice::<GenerateError>(&payload) {
                        return Err(error.error);
                    }
                    header = match serde_json::from_slice::<GenerateResponseHeader>(&payload) {
                        Ok(h) => h,
                        Err(err) => {
                            return Err(format!("Failed to decode IPC response payload: {err}"));
                        }
                    };
                    break;
                }
            }
        }

        drop(process.socket);
        let _ = header;
        Ok(())
    }

    #[cfg(not(unix))]
    fn spawn_generate_process<T: serde::Serialize>(_request: &T) -> Result<(u32, ()), String> {
        Err("Generated audio via generate is only available on Unix platforms".to_string())
    }

    #[cfg(not(unix))]
    fn communicate_with_generate_process<F>(
        _socket: (),
        _progress_callback: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, f32, &str),
    {
        Err("Generated audio via generate is only available on Unix platforms".to_string())
    }

    #[cfg(unix)]
    fn communicate_with_vocal_process<F>(
        mut process: BurnProcessHandle,
        mut progress_callback: F,
    ) -> Result<maolan_vocal::ipc::VocalResponse, String>
    where
        F: FnMut(&str, f32, &str),
    {
        use maolan_vocal::ipc::{VocalError, VocalProgress, VocalResponse};

        let response: VocalResponse;
        loop {
            let payload = match Self::read_ipc_payload(&mut process.socket) {
                Ok(payload) => payload,
                Err(err) => {
                    let stderr_tail = process
                        .stderr_log
                        .lock()
                        .ok()
                        .map(|log| log.join("\n"))
                        .unwrap_or_default();
                    let exit_status = process
                        .exit_status
                        .lock()
                        .ok()
                        .and_then(|status| *status)
                        .map(|status| status.to_string())
                        .unwrap_or_else(|| "unknown".to_string());
                    let stderr_suffix = if stderr_tail.trim().is_empty() {
                        String::new()
                    } else {
                        format!("\nChild stderr:\n{stderr_tail}")
                    };
                    return Err(format!(
                        "{err}\nmaolan-vocal exited before completing IPC (status: {exit_status}){stderr_suffix}"
                    ));
                }
            };

            if let Ok(progress) = serde_json::from_slice::<VocalProgress>(&payload) {
                progress_callback(&progress.phase, progress.progress, &progress.operation);
                continue;
            }
            if let Ok(error) = serde_json::from_slice::<VocalError>(&payload) {
                return Err(error.error);
            }
            response = match serde_json::from_slice::<VocalResponse>(&payload) {
                Ok(response) => response,
                Err(err) => {
                    return Err(format!("Failed to decode vocal IPC response: {err}"));
                }
            };
            break;
        }

        drop(process.socket);
        Ok(response)
    }

    #[cfg(not(unix))]
    fn spawn_vocal_process<T: serde::Serialize>(_request: &T) -> Result<(u32, ()), String> {
        Err("Vocal conversion is only available on Unix platforms".to_string())
    }

    #[cfg(not(unix))]
    fn communicate_with_vocal_process<F>(
        _socket: (),
        _progress_callback: F,
    ) -> Result<maolan_vocal::ipc::VocalResponse, String>
    where
        F: FnMut(&str, f32, &str),
    {
        Err("Vocal conversion is only available on Unix platforms".to_string())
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

    fn audio_clip_key(
        track_name: &str,
        clip_name: &str,
        start: usize,
        length: usize,
        offset: usize,
    ) -> AudioClipKey {
        AudioClipKey {
            track_name: track_name.to_string(),
            clip_name: clip_name.to_string(),
            start,
            length,
            offset,
        }
    }

    fn sanitize_peak_file_component(value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for ch in value.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        if out.is_empty() {
            "clip".to_string()
        } else {
            out
        }
    }

    fn build_peak_file_rel(track_name: &str, clip_idx: usize, clip_name: &str) -> String {
        let track = Self::sanitize_peak_file_component(track_name);
        let clip = Self::sanitize_peak_file_component(clip_name);
        format!("peaks/{}_{:04}_{}.json", track, clip_idx, clip)
    }

    fn peak_cache_metadata_path(peaks_path: &Path) -> PathBuf {
        let mut path = peaks_path.as_os_str().to_os_string();
        path.push(".meta");
        PathBuf::from(path)
    }

    fn peak_cache_source_metadata(
        source_path: &Path,
        clip_name: &str,
    ) -> Option<PeakCacheMetadata> {
        let metadata = fs::metadata(source_path).ok()?;
        if !metadata.is_file() {
            return None;
        }
        let modified_ns = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(PeakCacheMetadata {
            algorithm_version: PEAK_CACHE_ALGORITHM_VERSION,
            source: clip_name.to_string(),
            source_size: metadata.len(),
            source_modified_ns: u64::try_from(modified_ns).ok()?,
        })
    }

    fn read_peak_cache_metadata(peaks_path: &Path) -> io::Result<PeakCacheMetadata> {
        let file = File::open(Self::peak_cache_metadata_path(peaks_path))?;
        serde_json::from_reader(BufReader::new(file)).map_err(io::Error::other)
    }

    fn write_peak_cache_metadata(
        peaks_path: &Path,
        metadata: &PeakCacheMetadata,
    ) -> io::Result<()> {
        let file = File::create(Self::peak_cache_metadata_path(peaks_path))?;
        serde_json::to_writer(BufWriter::new(file), metadata).map_err(io::Error::other)
    }

    fn peak_cache_is_fresh(source_path: &Path, clip_name: &str, peaks_path: &Path) -> bool {
        let Ok(peak_file_metadata) = fs::metadata(peaks_path) else {
            return false;
        };
        if !peak_file_metadata.is_file() || peak_file_metadata.len() == 0 {
            return false;
        }

        let source = Self::peak_cache_source_metadata(source_path, clip_name);
        match Self::read_peak_cache_metadata(peaks_path) {
            Ok(saved) => {
                saved.algorithm_version == PEAK_CACHE_ALGORITHM_VERSION
                    && saved.source == clip_name
                    && source.as_ref().is_none_or(|source| source == &saved)
            }
            Err(err) if err.kind() != io::ErrorKind::NotFound => false,
            Err(_) => {
                if source.is_none() {
                    return true;
                }
                let (Ok(source_modified), Ok(peak_modified)) = (
                    fs::metadata(source_path).and_then(|metadata| metadata.modified()),
                    peak_file_metadata.modified(),
                ) else {
                    return false;
                };
                peak_modified >= source_modified
            }
        }
    }

    /// Decode `path` once via the engine's incremental [`StreamingDecoder`],
    /// accumulating min/max peak bins against `total_frames`. Calls `emit`
    /// with `(bin_start, bin_end, accum, touched)` whenever newly completed
    /// bins are available so callers can stream partial peak chunks. Returns
    /// the final `(accum, touched)` bin buffers.
    fn decode_streaming_peak_bins(
        path: &Path,
        total_frames: usize,
        mut emit: impl FnMut(usize, usize, &[Vec<[f32; 2]>], &[Vec<bool>]),
    ) -> std::io::Result<(PeakBins, PeakTouchedBins)> {
        let mut decoder = StreamingDecoder::new(path)?;
        let channels = decoder.channels();
        let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
        let mut accum = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        let mut touched = vec![vec![false; target_bins]; channels];
        let mut processed_frames = 0usize;
        let mut last_emitted_bin = 0usize;

        while let Some(chunk) = decoder.next_chunk(CHUNK_FRAMES)? {
            let frames_read = chunk.len() / channels;
            if frames_read == 0 {
                continue;
            }
            for (frame_offset, frame) in chunk.chunks(channels).enumerate() {
                let frame_index = processed_frames + frame_offset;
                if frame_index >= total_frames {
                    break;
                }
                let bin = ((frame_index * target_bins) / total_frames).min(target_bins - 1);
                for (channel_idx, sample) in frame.iter().enumerate() {
                    let s = sample.clamp(-1.0, 1.0);
                    if !touched[channel_idx][bin] {
                        accum[channel_idx][bin] = [s, s];
                        touched[channel_idx][bin] = true;
                    } else {
                        accum[channel_idx][bin][0] = accum[channel_idx][bin][0].min(s);
                        accum[channel_idx][bin][1] = accum[channel_idx][bin][1].max(s);
                    }
                }
            }
            processed_frames = processed_frames.saturating_add(frames_read);
            let emit_end = (((processed_frames * target_bins) / total_frames) + 1).min(target_bins);
            if emit_end > last_emitted_bin {
                emit(last_emitted_bin, emit_end, &accum, &touched);
                last_emitted_bin = emit_end;
            }
        }
        Ok((accum, touched))
    }

    fn compute_audio_clip_peaks(path: &Path) -> std::io::Result<ClipPeaks> {
        // Long files stream through the incremental decoder so the whole
        // file is never held in memory. `probe_audio_file` reports exact
        // frame counts for lossless containers; for formats with approximate
        // durations (e.g. MP3) bin boundaries may shift by a sub-bin amount.
        let probed_frames = probe_audio_file(path).ok().and_then(|info| info.frames);
        if let Some(total_frames) = probed_frames.filter(|frames| *frames > MAX_PEAK_BINS as u64) {
            let (accum, touched) =
                Self::decode_streaming_peak_bins(path, total_frames as usize, |_, _, _, _| {})?;
            if touched.iter().all(|ch| ch.iter().all(|t| !t)) {
                return Ok(Arc::new(Vec::new()));
            }
            let peaks = accum
                .iter()
                .zip(touched.iter())
                .map(|(bins, touched)| {
                    bins.iter()
                        .zip(touched.iter())
                        .map(|(pair, t)| if *t { *pair } else { [0.0_f32, 0.0_f32] })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(peaks));
        }

        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        let mut per_channel = vec![Vec::with_capacity(samples.len() / channels + 1); channels];
        for frame in samples.chunks(channels) {
            for (channel_idx, sample) in frame.iter().enumerate() {
                per_channel[channel_idx].push(sample.clamp(-1.0, 1.0));
            }
        }

        if per_channel.iter().all(|ch| ch.is_empty()) {
            return Ok(Arc::new(Vec::new()));
        }

        let target_bins = per_channel
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .clamp(1024, MAX_PEAK_BINS);

        let mut peaks = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        for channel_idx in 0..channels {
            let samples = &per_channel[channel_idx];
            if samples.is_empty() {
                continue;
            }
            let mut touched = vec![false; target_bins];
            for (i, sample) in samples.iter().enumerate() {
                let bin = (i * target_bins) / samples.len();
                let idx = bin.min(target_bins - 1);
                if !touched[idx] {
                    peaks[channel_idx][idx] = [*sample, *sample];
                    touched[idx] = true;
                } else {
                    peaks[channel_idx][idx][0] = peaks[channel_idx][idx][0].min(*sample);
                    peaks[channel_idx][idx][1] = peaks[channel_idx][idx][1].max(*sample);
                }
            }
        }
        Ok(Arc::new(peaks))
    }

    fn read_clip_peaks_file(path: &Path) -> std::io::Result<ClipPeaks> {
        let file = File::open(path)?;
        let json: Value = serde_json::from_reader(BufReader::new(file))?;
        let peaks_val = json.get("peaks").cloned().unwrap_or(Value::Null);
        let Some(root) = peaks_val.as_array() else {
            return Ok(Arc::new(Vec::new()));
        };

        if root.first().is_some_and(Value::is_number) {
            let mono = root
                .iter()
                .filter_map(Value::as_f64)
                .map(|v| {
                    let a = (v as f32).abs().clamp(0.0, 1.0);
                    [-a, a]
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(if mono.is_empty() {
                Vec::new()
            } else {
                vec![mono]
            }));
        }

        let first = root.first();
        if first.is_some_and(|v| {
            v.as_array()
                .is_some_and(|a| a.len() == 2 && a[0].is_number() && a[1].is_number())
        }) {
            let mono = root
                .iter()
                .filter_map(Value::as_array)
                .filter_map(|pair| {
                    let min = pair.first()?.as_f64()? as f32;
                    let max = pair.get(1)?.as_f64()? as f32;
                    Some([min.min(max).clamp(-1.0, 1.0), min.max(max).clamp(-1.0, 1.0)])
                })
                .collect::<Vec<_>>();
            return Ok(Arc::new(if mono.is_empty() {
                Vec::new()
            } else {
                vec![mono]
            }));
        }

        let mut per_channel: Vec<Vec<[f32; 2]>> = Vec::with_capacity(root.len());
        for channel in root {
            let Some(arr) = channel.as_array() else {
                continue;
            };
            let mut ch = Vec::with_capacity(arr.len());
            for peak in arr {
                if let Some(pair) = peak.as_array()
                    && pair.len() == 2
                    && let (Some(min), Some(max)) = (
                        pair.first().and_then(Value::as_f64),
                        pair.get(1).and_then(Value::as_f64),
                    )
                {
                    let min = min as f32;
                    let max = max as f32;
                    ch.push([min.min(max).clamp(-1.0, 1.0), min.max(max).clamp(-1.0, 1.0)]);
                    continue;
                }
                if let Some(v) = peak.as_f64() {
                    let a = (v as f32).abs().clamp(0.0, 1.0);
                    ch.push([-a, a]);
                }
            }
            per_channel.push(ch);
        }
        Ok(Arc::new(per_channel))
    }

    fn stream_peak_file_to_queue(
        peaks_path: &Path,
        track_name: String,
        clip_name: String,
        start: usize,
        length: usize,
        offset: usize,
    ) -> std::io::Result<()> {
        let peaks = Self::read_clip_peaks_file(peaks_path)?;
        if peaks.is_empty() {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: 0,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let channels = peaks.len();
        let target_bins = peaks.first().map(Vec::len).unwrap_or(0);
        if target_bins == 0 {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let mut bin_start = 0usize;
        while bin_start < target_bins {
            let end = (bin_start + BINS_PER_UPDATE).min(target_bins);
            let mut chunk = vec![Vec::with_capacity(end - bin_start); channels];
            for (channel_idx, chunk_channel) in chunk.iter_mut().enumerate().take(channels) {
                if let Some(channel) = peaks.get(channel_idx) {
                    chunk_channel.extend_from_slice(&channel[bin_start..end]);
                }
            }
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name: track_name.clone(),
                    clip_name: clip_name.clone(),
                    start,
                    length,
                    offset,
                    channels,
                    target_bins,
                    bin_start,
                    peaks: chunk,
                    done: false,
                });
            }
            bin_start = end;
        }

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.push(AudioPeakChunkUpdate {
                track_name,
                clip_name,
                start,
                length,
                offset,
                channels,
                target_bins,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }
        Ok(())
    }

    fn stream_audio_clip_peaks_to_queue(
        path: &Path,
        track_name: String,
        clip_name: String,
        start: usize,
        length: usize,
        offset: usize,
    ) -> std::io::Result<()> {
        // Long files stream through the incremental decoder so the whole
        // file is never held in memory (see `compute_audio_clip_peaks`).
        let probed_frames = probe_audio_file(path).ok().and_then(|info| info.frames);
        if let Some(total_frames) = probed_frames.filter(|frames| *frames > MAX_PEAK_BINS as u64) {
            let total_frames = total_frames as usize;
            let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
            let (accum, _touched) = Self::decode_streaming_peak_bins(
                path,
                total_frames,
                |bin_start, bin_end, accum, touched| {
                    let mut peaks_chunk =
                        vec![Vec::with_capacity(bin_end - bin_start); accum.len()];
                    for (channel_idx, chunk_channel) in peaks_chunk.iter_mut().enumerate() {
                        for bin in bin_start..bin_end {
                            let pair = if touched[channel_idx][bin] {
                                accum[channel_idx][bin]
                            } else {
                                [0.0_f32, 0.0_f32]
                            };
                            chunk_channel.push(pair);
                        }
                    }
                    if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                        queue.push(AudioPeakChunkUpdate {
                            track_name: track_name.clone(),
                            clip_name: clip_name.clone(),
                            start,
                            length,
                            offset,
                            channels: accum.len(),
                            target_bins,
                            bin_start,
                            peaks: peaks_chunk,
                            done: false,
                        });
                    }
                },
            )?;
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: accum.len(),
                    target_bins,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        let total_frames = samples.len() / channels.max(1);
        if total_frames == 0 {
            if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                queue.push(AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
            return Ok(());
        }

        let target_bins = total_frames.clamp(1024, MAX_PEAK_BINS);
        let mut accum = vec![vec![[0.0_f32, 0.0_f32]; target_bins]; channels];
        let mut touched = vec![vec![false; target_bins]; channels];
        let mut processed_frames = 0usize;
        let mut last_emitted_bin = 0usize;
        let mut sample_offset = 0usize;

        while processed_frames < total_frames {
            let frames_to_read = (total_frames - processed_frames).min(CHUNK_FRAMES);
            let samples_to_read = frames_to_read.saturating_mul(channels);
            let end = (sample_offset + samples_to_read).min(samples.len());
            let chunk = &samples[sample_offset..end];
            if chunk.is_empty() {
                break;
            }
            let frames_read = chunk.len() / channels.max(1);
            if frames_read == 0 {
                break;
            }
            sample_offset = sample_offset.saturating_add(chunk.len());

            for (frame_offset, frame) in chunk.chunks(channels).enumerate() {
                let frame_index = processed_frames + frame_offset;
                let bin = ((frame_index * target_bins) / total_frames).min(target_bins - 1);
                for (channel_idx, sample) in frame.iter().enumerate() {
                    let s = sample.clamp(-1.0, 1.0);
                    if !touched[channel_idx][bin] {
                        accum[channel_idx][bin] = [s, s];
                        touched[channel_idx][bin] = true;
                    } else {
                        accum[channel_idx][bin][0] = accum[channel_idx][bin][0].min(s);
                        accum[channel_idx][bin][1] = accum[channel_idx][bin][1].max(s);
                    }
                }
            }

            processed_frames = processed_frames.saturating_add(frames_read);
            let emit_end = (((processed_frames * target_bins) / total_frames) + 1).min(target_bins);
            if emit_end > last_emitted_bin {
                let mut peaks_chunk =
                    vec![Vec::with_capacity(emit_end - last_emitted_bin); channels];
                for channel_idx in 0..channels {
                    for bin in last_emitted_bin..emit_end {
                        let pair = if touched[channel_idx][bin] {
                            accum[channel_idx][bin]
                        } else {
                            [0.0_f32, 0.0_f32]
                        };
                        peaks_chunk[channel_idx].push(pair);
                    }
                }
                if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
                    queue.push(AudioPeakChunkUpdate {
                        track_name: track_name.clone(),
                        clip_name: clip_name.clone(),
                        start,
                        length,
                        offset,
                        channels,
                        target_bins,
                        bin_start: last_emitted_bin,
                        peaks: peaks_chunk,
                        done: false,
                    });
                }
                last_emitted_bin = emit_end;
            }
        }

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.push(AudioPeakChunkUpdate {
                track_name,
                clip_name,
                start,
                length,
                offset,
                channels,
                target_bins,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }
        Ok(())
    }

    fn audio_clip_source_length(path: &Path) -> std::io::Result<usize> {
        let (samples, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        Ok(samples.len() / channels.max(1))
    }

    #[allow(dead_code)]
    fn audio_clip_channel_count(path: &Path) -> std::io::Result<usize> {
        let (_, channels, _) = decode_audio_to_f32_interleaved_sync(path)?;
        Ok(channels.max(1))
    }

    fn write_wav_f32(
        path: &Path,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
    ) -> io::Result<()> {
        maolan_engine::audio_codec::encode_audio_to_file(
            path,
            samples,
            channels.max(1),
            sample_rate,
            AudioEncodeFormat::Wav(WavBitDepth::Float32),
            AudioDither::None,
        )
    }

    fn file_extension_lower(path: &Path) -> Option<String> {
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.trim_matches('.').to_ascii_lowercase())
    }

    fn normalize_session_media_rel(path: &str) -> Option<String> {
        let candidate = Path::new(path);
        if candidate.is_absolute() {
            return None;
        }

        let mut parts = Vec::new();
        for component in candidate.components() {
            match component {
                std::path::Component::Normal(part) => {
                    parts.push(part.to_string_lossy().to_string());
                }
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join("/"))
        }
    }

    fn is_cleanup_target_rel(path: &str) -> bool {
        if path.starts_with("data/") {
            return true;
        }

        if path.starts_with("audio/") || path.starts_with("midi/") {
            let rel_path = Path::new(path);
            let Some(ext) = Self::file_extension_lower(rel_path) else {
                return false;
            };
            if matches!(ext.as_str(), "wav" | "mid" | "midi") {
                return true;
            }
            if path.starts_with("audio/") && ext == "txt" {
                let stem = rel_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("");
                return stem.contains("_pitchmap");
            }
            return false;
        }

        let extension = Path::new(path).extension().and_then(|ext| ext.to_str());
        (path.starts_with("peaks/") && matches!(extension, Some("json" | "meta")))
            || (path.starts_with("pitch/") && extension == Some("json"))
    }

    fn insert_referenced_session_media_path(referenced: &mut HashSet<String>, path: &str) {
        let Some(rel) = Self::normalize_session_media_rel(path) else {
            return;
        };
        if Self::is_cleanup_target_rel(&rel) {
            if rel.starts_with("peaks/")
                && Path::new(&rel).extension().and_then(|ext| ext.to_str()) == Some("json")
            {
                referenced.insert(format!("{rel}.meta"));
            }
            referenced.insert(rel);
        }
    }

    fn pitch_correction_cache_rel(
        source_name: &str,
        source_offset: usize,
        source_length: usize,
        detector: maolan_engine::message::PitchCorrectionDetector,
    ) -> String {
        let mut hasher = DefaultHasher::new();
        source_name.hash(&mut hasher);
        source_offset.hash(&mut hasher);
        source_length.hash(&mut hasher);
        detector.hash(&mut hasher);
        format!("pitch/{:016x}.json", hasher.finish())
    }

    fn insert_pitch_correction_cache_reference(
        referenced: &mut HashSet<String>,
        clip: &crate::state::AudioClip,
    ) {
        let Some(source_name) = clip.pitch_correction_source_name.as_deref() else {
            return;
        };
        let Some(source_rel) = Self::normalize_session_media_rel(source_name) else {
            return;
        };
        let cache_rel = Self::pitch_correction_cache_rel(
            &source_rel,
            clip.pitch_correction_source_offset.unwrap_or(clip.offset),
            clip.pitch_correction_source_length.unwrap_or(clip.length),
            clip.pitch_correction_detector,
        );
        referenced.insert(cache_rel);
    }

    fn referenced_session_media_paths_from_tracks(
        tracks: &[crate::state::Track],
    ) -> HashSet<String> {
        let mut referenced = HashSet::new();

        for track in tracks {
            for clip in &track.audio.clips {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
                if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, source_name);
                }
                if let Some(peaks_file) = clip.peaks_file.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, peaks_file);
                }
                Self::insert_pitch_correction_cache_reference(&mut referenced, clip);
            }
            for clip in &track.midi.clips {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
            }
            for clip in &track.frozen_audio_backup {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
                if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, source_name);
                }
                if let Some(peaks_file) = clip.peaks_file.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, peaks_file);
                }
                Self::insert_pitch_correction_cache_reference(&mut referenced, clip);
            }
            for clip in &track.frozen_midi_backup {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
            }
            if let Some(render_clip) = track.frozen_render_clip.as_deref() {
                Self::insert_referenced_session_media_path(&mut referenced, render_clip);
            }
        }

        referenced
    }

    fn insert_plugin_asset_paths(
        referenced: &mut HashSet<String>,
        value: &Value,
        session_root: &Path,
    ) {
        match value {
            Value::String(path) => {
                let path = Path::new(path);
                let relative = if path.is_absolute() {
                    let Ok(relative) = path.strip_prefix(session_root) else {
                        return;
                    };
                    relative.to_string_lossy().replace('\\', "/")
                } else {
                    path.to_string_lossy().replace('\\', "/")
                };
                if relative.starts_with("data/") {
                    Self::insert_referenced_session_media_path(referenced, &relative);
                }
            }
            Value::Array(values) => {
                let bytes: Option<Vec<u8>> = values
                    .iter()
                    .map(|value| value.as_u64().map(|byte| byte as u8))
                    .collect();
                if let Some(bytes) = bytes {
                    let payload = if bytes.starts_with(b"maolan-modeler-state-") {
                        bytes
                            .iter()
                            .position(|byte| *byte == b'\n')
                            .map(|newline| &bytes[newline + 1..])
                    } else {
                        Some(bytes.as_slice())
                    };
                    if let Some(payload) = payload
                        && let Ok(value) = serde_json::from_slice::<Value>(payload)
                    {
                        Self::insert_plugin_asset_paths(referenced, &value, session_root);
                    }
                } else {
                    for value in values {
                        Self::insert_plugin_asset_paths(referenced, value, session_root);
                    }
                }
            }
            Value::Object(values) => {
                for value in values.values() {
                    Self::insert_plugin_asset_paths(referenced, value, session_root);
                }
            }
            _ => {}
        }
    }

    fn insert_plugin_asset_paths_from_tracks(
        referenced: &mut HashSet<String>,
        tracks: &[crate::state::Track],
        session_root: &Path,
    ) {
        for track in tracks {
            for clip in &track.audio.clips {
                if let Some(graph) = &clip.plugin_graph_json {
                    Self::insert_plugin_asset_paths(referenced, graph, session_root);
                }
            }
        }
    }

    fn insert_referenced_unused_clip_paths(
        referenced: &mut HashSet<String>,
        audio_clips: &[crate::state::AudioClip],
        midi_clips: &[crate::state::MIDIClip],
    ) {
        for clip in audio_clips {
            Self::insert_referenced_session_media_path(referenced, &clip.name);
            if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                Self::insert_referenced_session_media_path(referenced, source_name);
            }
            if let Some(peaks_file) = clip.peaks_file.as_deref() {
                Self::insert_referenced_session_media_path(referenced, peaks_file);
            }
            Self::insert_pitch_correction_cache_reference(referenced, clip);
        }
        for clip in midi_clips {
            Self::insert_referenced_session_media_path(referenced, &clip.name);
        }
    }

    #[cfg(test)]
    fn referenced_session_media_paths(state: &crate::state::StateData) -> HashSet<String> {
        let mut referenced = Self::referenced_session_media_paths_from_tracks(&state.tracks);
        Self::insert_referenced_unused_clip_paths(
            &mut referenced,
            &state.unused_audio_clips,
            &state.unused_midi_clips,
        );
        referenced
    }

    fn referenced_session_media_paths_from_file(
        path: &Path,
        session_root: &Path,
    ) -> io::Result<HashSet<String>> {
        #[derive(serde::Deserialize)]
        struct SessionFileTracks {
            #[serde(default)]
            tracks: Vec<crate::state::Track>,
            #[serde(default)]
            unused_audio_clips: Vec<crate::state::AudioClip>,
            #[serde(default)]
            unused_midi_clips: Vec<crate::state::MIDIClip>,
            #[serde(default)]
            session_matrix: Option<crate::state::SessionMatrix>,
            #[serde(default)]
            graphs: serde_json::Map<String, Value>,
        }

        let file = std::fs::File::open(path)?;
        let reader = std::io::BufReader::new(file);
        let session: SessionFileTracks = serde_json::from_reader(reader)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut referenced = Self::referenced_session_media_paths_from_tracks(&session.tracks);
        Self::insert_referenced_unused_clip_paths(
            &mut referenced,
            &session.unused_audio_clips,
            &session.unused_midi_clips,
        );
        Self::insert_plugin_asset_paths_from_tracks(&mut referenced, &session.tracks, session_root);
        for graph in session.graphs.values() {
            Self::insert_plugin_asset_paths(&mut referenced, graph, session_root);
        }

        // Session slots reference clips by id. Make sure media files for those
        // clips survive cleanup, even when the clip lives in the unused pool.
        if let Some(matrix) = session.session_matrix {
            let mut clip_id_to_name: std::collections::HashMap<&str, &str> =
                std::collections::HashMap::new();
            for track in &session.tracks {
                for clip in &track.audio.clips {
                    clip_id_to_name.insert(&clip.id, &clip.name);
                }
                for clip in &track.midi.clips {
                    clip_id_to_name.insert(&clip.id, &clip.name);
                }
            }
            for clip in &session.unused_audio_clips {
                clip_id_to_name.insert(&clip.id, &clip.name);
            }
            for clip in &session.unused_midi_clips {
                clip_id_to_name.insert(&clip.id, &clip.name);
            }
            for slot in matrix.slots.values().flat_map(|slots| slots.iter()) {
                if let Some(clip_ref) = &slot.clip
                    && let Some(name) = clip_id_to_name.get(clip_ref.clip_id.as_str())
                {
                    Self::insert_referenced_session_media_path(&mut referenced, name);
                }
            }
        }

        Ok(referenced)
    }

    fn collect_cleanup_candidate_files(
        dir: &Path,
        session_root: &Path,
        referenced: &HashSet<String>,
        out: &mut Vec<(PathBuf, String)>,
    ) -> io::Result<()> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                Self::collect_cleanup_candidate_files(&path, session_root, referenced, out)?;
                continue;
            }
            if !file_type.is_file() {
                continue;
            }

            let Ok(rel_path) = path.strip_prefix(session_root) else {
                continue;
            };
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            if Self::is_cleanup_target_rel(&rel) && !referenced.contains(&rel) {
                out.push((path, rel));
            }
        }

        Ok(())
    }

    fn delete_unused_session_media_files(
        &self,
        session_root: &Path,
    ) -> Result<SessionMediaCleanupReport, String> {
        let report = Self::delete_unused_session_media_files_for(
            &self.state,
            &self.session_branch,
            session_root,
        )?;
        if !report.deleted_clips.is_empty() {
            self.try_send_engine(EngineMessage::Request(Action::DeleteUnusedClips {
                clip_ids: report.deleted_clips.clone(),
            }));
        }
        Ok(report)
    }

    fn delete_unused_session_media_files_for(
        state: &crate::state::State,
        session_branch: &str,
        session_root: &Path,
    ) -> Result<SessionMediaCleanupReport, String> {
        // Track-only references from the in-memory current branch.
        let mut referenced = {
            let state = state.read().expect("state lock poisoned");
            Self::referenced_session_media_paths_from_tracks(&state.tracks)
        };
        {
            let state = state.read().expect("state lock poisoned");
            Self::insert_plugin_asset_paths_from_tracks(
                &mut referenced,
                &state.tracks,
                session_root,
            );
            for (plugins, _) in state.plugin_graphs_by_track.values() {
                for plugin in plugins {
                    if let Some(plugin_state) = &plugin.state {
                        Self::insert_plugin_asset_paths(
                            &mut referenced,
                            plugin_state,
                            session_root,
                        );
                    }
                }
            }
        }

        // Other branch files contribute track and unused-pool references. The
        // current branch file is skipped: in-memory state is authoritative.
        let current_branch_file = format!("{session_branch}.json");
        if let Ok(entries) = std::fs::read_dir(session_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                    continue;
                };
                if ext != "json" {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && stem.starts_with('.')
                {
                    continue;
                }
                if path.file_name().and_then(|s| s.to_str()) == Some(current_branch_file.as_str()) {
                    continue;
                }
                match Self::referenced_session_media_paths_from_file(&path, session_root) {
                    Ok(refs) => referenced.extend(refs),
                    Err(_e) => {}
                }
            }
        }

        // Unused clips whose main media path is not referenced anywhere else
        // can be deleted completely. Clips still referenced by a live-view
        // session slot are in use and must survive.
        let mut deletable: Vec<String> = Vec::new();
        {
            let state = state.read().expect("state lock poisoned");
            let live_ids = state.session.slot_referenced_clip_ids();
            for clip in &state.unused_audio_clips {
                if live_ids.contains(&clip.id) {
                    continue;
                }
                if Self::normalize_session_media_rel(&clip.name)
                    .is_some_and(|rel| !referenced.contains(&rel))
                {
                    deletable.push(clip.id.clone());
                }
            }
            for clip in &state.unused_midi_clips {
                if live_ids.contains(&clip.id) {
                    continue;
                }
                if Self::normalize_session_media_rel(&clip.name)
                    .is_some_and(|rel| !referenced.contains(&rel))
                {
                    deletable.push(clip.id.clone());
                }
            }
        }

        let mut report = SessionMediaCleanupReport::default();
        if !deletable.is_empty() {
            {
                let mut state = state.write().expect("state lock poisoned");
                state
                    .unused_audio_clips
                    .retain(|clip| !deletable.contains(&clip.id));
                state
                    .unused_midi_clips
                    .retain(|clip| !deletable.contains(&clip.id));
            }
            report.deleted_clips = deletable;
        }

        // Surviving unused clips keep their media referenced.
        {
            let state = state.read().expect("state lock poisoned");
            Self::insert_referenced_unused_clip_paths(
                &mut referenced,
                &state.unused_audio_clips,
                &state.unused_midi_clips,
            );
        }

        let mut candidates = Vec::new();
        Self::collect_cleanup_candidate_files(
            &session_root.join("audio"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan audio/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("midi"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan midi/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("peaks"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan peaks/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("pitch"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan pitch/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("data"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan data/: {e}"))?;
        candidates.sort_by(|a, b| a.1.cmp(&b.1));

        for (path, rel) in candidates {
            match fs::remove_file(&path) {
                Ok(()) => report.deleted_files.push(rel),
                Err(e) => report.failed_files.push(format!("{rel} ({e})")),
            }
        }

        Ok(report)
    }

    fn collect_to_session(&mut self) -> Result<String, String> {
        if self.pending.collect_to_session_operation.is_some() {
            return Err("A plugin resource collection is already in progress".to_string());
        }
        let Some(session_root) = self.session_dir.clone() else {
            return Err("Collect requires an opened/saved session folder".to_string());
        };

        let data_dir = session_root.join("data");
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Failed to create data directory: {e}"))?;
        let groove_count = crate::clip_groove::consolidate_grooves(&session_root)
            .map_err(|error| format!("Failed to collect groove templates: {error}"))?;

        let mut clap_refs: Vec<PluginInstanceRef> = Vec::new();
        let mut lv2_refs: Vec<PluginInstanceRef> = Vec::new();

        {
            let state = self.state.read().expect("state lock poisoned");
            for (track_name, (plugins, _connections)) in &state.plugin_graphs_by_track {
                for plugin in plugins {
                    let plugin_ref = PluginInstanceRef::Track {
                        track_name: track_name.clone(),
                        instance_id: plugin.instance_id,
                    };
                    if plugin.format.eq_ignore_ascii_case("CLAP") {
                        clap_refs.push(plugin_ref);
                    } else if plugin.format.eq_ignore_ascii_case("LV2") {
                        lv2_refs.push(plugin_ref);
                    }
                }
            }
            for track in &state.tracks {
                for (clip_idx, clip) in track.audio.clips.iter().enumerate() {
                    if let Some(graph) = clip.plugin_graph_json.as_ref()
                        && let Some(plugins) = graph.get("plugins").and_then(Value::as_array)
                    {
                        for plugin in plugins {
                            let format = plugin
                                .get("format")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let Some(instance_id) = plugin
                                .get("instance_id")
                                .and_then(Value::as_u64)
                                .map(|n| n as usize)
                            else {
                                continue;
                            };
                            let plugin_ref = PluginInstanceRef::Clip {
                                track_name: track.name.clone(),
                                clip_idx,
                                instance_id,
                            };
                            if format.eq_ignore_ascii_case("CLAP") {
                                clap_refs.push(plugin_ref);
                            } else if format.eq_ignore_ascii_case("LV2") {
                                lv2_refs.push(plugin_ref);
                            }
                        }
                    }
                }
            }
        }

        if clap_refs.is_empty() && lv2_refs.is_empty() {
            return if groove_count == 0 {
                Ok("No plugin resources or groove templates to collect".to_string())
            } else {
                Ok(format!(
                    "Collected {groove_count} groove template(s) into grooves/"
                ))
            };
        }

        let mut pending_clap_refs = HashSet::new();
        for plugin_ref in &clap_refs {
            pending_clap_refs.insert(plugin_ref.clone());
        }

        self.pending.collect_to_session_operation = Some(CollectToSessionOperation {
            session_root,
            data_dir: data_dir.clone(),
            pending_clap_refs,
            pending_state_refs: HashSet::new(),
            copied_files: HashMap::new(),
            groove_count,
            finish: CollectResourceFinish::SaveSession,
        });

        for plugin_ref in &lv2_refs {
            Self::send_resource_dir_action(plugin_ref, "LV2", &data_dir, true);
        }
        for plugin_ref in &clap_refs {
            Self::send_clap_collect_resources_action(plugin_ref, &data_dir);
        }

        Ok("Collecting plugin files...".to_string())
    }

    fn send_resource_dir_action(
        plugin_ref: &PluginInstanceRef,
        format: &str,
        data_dir: &Path,
        shared: bool,
    ) {
        let action = Self::resource_dir_action(plugin_ref, format, data_dir, shared);
        tokio::spawn(async move {
            if let Err(err) = CLIENT.send(EngineMessage::Request(action)).await {
                eprintln!("failed to send plugin resource action to engine: {err}");
            }
        });
    }

    fn resource_dir_action(
        plugin_ref: &PluginInstanceRef,
        format: &str,
        data_dir: &Path,
        shared: bool,
    ) -> Action {
        let directory = data_dir.to_string_lossy().to_string();
        match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackSetPluginResourceDir {
                track_name: track_name.clone(),
                instance_id: *instance_id,
                format: format.to_string(),
                directory,
                shared,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipSetPluginResourceDir {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
                format: format.to_string(),
                directory,
                shared,
            },
        }
    }

    fn send_clap_collect_resources_action(plugin_ref: &PluginInstanceRef, data_dir: &Path) {
        let set_directory = Self::resource_dir_action(plugin_ref, "CLAP", data_dir, true);
        let action = match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackClapCollectResources {
                track_name: track_name.clone(),
                instance_id: *instance_id,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipClapCollectResources {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
            },
        };
        tokio::spawn(async move {
            // Queue both requests in order; separate tasks can collect before
            // the plugin has received its destination directory.
            if let Err(err) = CLIENT.send(EngineMessage::Request(set_directory)).await {
                eprintln!("failed to set CLAP resource directory: {err}");
                return;
            }
            if let Err(err) = CLIENT.send(EngineMessage::Request(action)).await {
                eprintln!("failed to send CLAP resource action to engine: {err}");
            }
        });
    }

    fn handle_clap_resource_files_response(
        &mut self,
        plugin_ref: &PluginInstanceRef,
        files: &[(u32, String)],
    ) -> Task<Message> {
        tracing::info!(?plugin_ref, ?files, "Received CLAP resource files");
        let Some(op) = self.pending.collect_to_session_operation.as_mut() else {
            return Task::none();
        };
        if !op.pending_clap_refs.remove(plugin_ref) {
            return Task::none();
        }

        for (_index, rel) in files {
            if rel.is_empty() {
                continue;
            }
            let rel_path = Path::new(rel);
            if rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
            {
                tracing::warn!(?plugin_ref, %rel, "Ignoring unsafe CLAP resource path");
                continue;
            }
            // The plugin already copied the file into the resource directory
            // and updated itself; record the mapping so the saved session can
            // reference the portable data/ path.
            op.copied_files
                .insert(op.data_dir.join(rel), format!("data/{rel}"));
        }

        // Plugins without resources need no new snapshot (and may not
        // implement the CLAP state extension).
        if files.is_empty() {
            if op.pending_clap_refs.is_empty() && op.pending_state_refs.is_empty() {
                return self.finish_collect_to_session();
            }
            return Task::none();
        }

        // Collection updates the live plugin's paths. Refresh our saved state
        // before rewriting those paths or saving the session/template.
        op.pending_state_refs.insert(plugin_ref.clone());
        let action = match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackClapSnapshotState {
                track_name: track_name.clone(),
                instance_id: *instance_id,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipClapSnapshotState {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
            },
        };
        self.send(action)
    }

    fn handle_collected_plugin_state(&mut self, plugin_ref: &PluginInstanceRef) -> Task<Message> {
        let Some(op) = self.pending.collect_to_session_operation.as_mut() else {
            return Task::none();
        };
        if op.pending_state_refs.remove(plugin_ref)
            && op.pending_clap_refs.is_empty()
            && op.pending_state_refs.is_empty()
        {
            return self.finish_collect_to_session();
        }
        Task::none()
    }

    fn finish_collect_to_session(&mut self) -> Task<Message> {
        let Some(op) = self.pending.collect_to_session_operation.take() else {
            return Task::none();
        };

        let copied_count = op.copied_files.len();
        let mut message = if copied_count == 0 {
            "No external CLAP files needed collecting".to_string()
        } else {
            format!("Collected {copied_count} plugin file(s) into data/")
        };
        if op.groove_count > 0 {
            message.push_str(&format!(
                "; collected {} groove template(s) into grooves/",
                op.groove_count
            ));
        }

        if !op.copied_files.is_empty() {
            self.rewrite_collected_plugin_state_paths(&op.session_root, &op.copied_files);
        }

        match op.finish {
            CollectResourceFinish::SaveSession => {
                if let Some(path) = self.session_dir.as_ref()
                    && let Err(e) = self.save(path.to_string_lossy().to_string())
                {
                    self.state.write().expect("state lock poisoned").message =
                        format!("{message}; failed to save session: {e}");
                    return Task::none();
                }
                self.state.write().expect("state lock poisoned").message = message;
                Task::none()
            }
            CollectResourceFinish::SaveTrackTemplate { track_name, path } => {
                self.state.write().expect("state lock poisoned").message =
                    format!("Saving template for {track_name}...");
                self.save_track_as_template(&track_name, path)
            }
        }
    }

    fn read_utf8_string_from_bytes(bytes: &[u8], start: usize) -> Option<(usize, String)> {
        let mut end = start;
        while end < bytes.len() {
            match std::str::from_utf8(&bytes[end..end + 1]) {
                Ok(_)
                    if bytes[end].is_ascii_graphic()
                        || bytes[end] == b' '
                        || bytes[end] == b'\\'
                        || bytes[end] == b'/'
                        || bytes[end] == b'.'
                        || bytes[end] == b'_'
                        || bytes[end] == b'-' => {}
                _ => break,
            }
            end += 1;
        }
        if end - start < 4 {
            return None;
        }
        let s = std::str::from_utf8(&bytes[start..end]).ok()?;
        Some((end, s.to_string()))
    }

    fn rewrite_collected_plugin_state_paths(
        &mut self,
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) {
        let mut state = self.state.write().expect("state lock poisoned");
        for (plugins, _connections) in state.plugin_graphs_by_track.values_mut() {
            for plugin in plugins.iter_mut() {
                if let Some(ref mut plugin_state) = plugin.state {
                    *plugin_state =
                        Self::rewrite_plugin_state_paths(plugin_state, session_root, copied_files);
                }
            }
        }
        for track in state.tracks.iter_mut() {
            for clip in track.audio.clips.iter_mut() {
                if let Some(ref mut graph) = clip.plugin_graph_json
                    && let Some(plugins) = graph.get_mut("plugins").and_then(Value::as_array_mut)
                {
                    for plugin in plugins.iter_mut() {
                        if let Some(plugin_state) = plugin.get_mut("state") {
                            *plugin_state = Self::rewrite_plugin_state_paths(
                                plugin_state,
                                session_root,
                                copied_files,
                            );
                        }
                    }
                }
            }
        }
    }

    fn rewrite_plugin_state_paths(
        state: &Value,
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) -> Value {
        match state {
            Value::String(s) => {
                let resolved = Self::resolve_session_external_path(session_root, s);
                if let Some(dst_rel) = copied_files.get(&resolved) {
                    Value::String(dst_rel.clone())
                } else {
                    state.clone()
                }
            }
            Value::Array(arr) => {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u8))
                    .collect();
                if !bytes.is_empty() {
                    let rewritten = Self::rewrite_bytes_paths(&bytes, session_root, copied_files);
                    if rewritten != bytes {
                        return Value::Array(
                            rewritten
                                .into_iter()
                                .map(|b| Value::Number(serde_json::Number::from(b)))
                                .collect(),
                        );
                    }
                }
                Value::Array(
                    arr.iter()
                        .map(|v| Self::rewrite_plugin_state_paths(v, session_root, copied_files))
                        .collect(),
                )
            }
            Value::Object(obj) => {
                let mut new_obj = serde_json::Map::new();
                for (k, v) in obj {
                    new_obj.insert(
                        k.clone(),
                        Self::rewrite_plugin_state_paths(v, session_root, copied_files),
                    );
                }
                Value::Object(new_obj)
            }
            _ => state.clone(),
        }
    }

    fn map_json_state_bytes(bytes: &[u8], map: impl FnOnce(&Value) -> Value) -> Option<Vec<u8>> {
        let (prefix, value) = if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
            (&bytes[..0], value)
        } else {
            // Modeler state has a version header followed by a JSON document.
            let start = bytes.iter().position(|byte| *byte == b'\n')? + 1;
            let value = serde_json::from_slice::<Value>(&bytes[start..]).ok()?;
            (&bytes[..start], value)
        };
        let mapped = map(&value);
        if mapped == value {
            return Some(bytes.to_vec());
        }
        let mut result = prefix.to_vec();
        result.extend(serde_json::to_vec(&mapped).ok()?);
        Some(result)
    }

    fn rewrite_bytes_paths(
        bytes: &[u8],
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) -> Vec<u8> {
        if let Some(mapped) = Self::map_json_state_bytes(bytes, |value| {
            Self::rewrite_plugin_state_paths(value, session_root, copied_files)
        }) {
            return mapped;
        }
        let mut result = bytes.to_vec();
        let mut offset = 0;
        while offset + 4 <= result.len() {
            if let Some((end, s)) = Self::read_utf8_string_from_bytes(&result, offset) {
                let resolved = Self::resolve_session_external_path(session_root, &s);
                if let Some(dst_rel) = copied_files.get(&resolved) {
                    let before = result.len();
                    result.splice(offset..end, dst_rel.bytes());
                    let after = result.len();
                    offset = end + after - before;
                    continue;
                }
                offset = end;
            } else {
                offset += 1;
            }
        }
        result
    }

    /// Resolves relative `data/<file>` paths inside plugin state to absolute
    /// paths so the plugin can load them after the session is opened.
    fn resolve_collected_plugin_state_paths(state: &Value, session_root: &Path) -> Value {
        Self::resolve_plugin_state_paths_impl(state, session_root)
    }

    fn resolve_plugin_state_paths_impl(value: &Value, session_root: &Path) -> Value {
        match value {
            Value::String(s) => {
                let resolved = Self::resolve_session_relative_path(session_root, s);
                Value::String(resolved.to_string_lossy().to_string())
            }
            Value::Array(arr) => {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u8))
                    .collect();
                if !bytes.is_empty() {
                    let rewritten = Self::resolve_bytes_paths(&bytes, session_root);
                    if rewritten != bytes {
                        return Value::Array(
                            rewritten
                                .into_iter()
                                .map(|b| Value::Number(serde_json::Number::from(b)))
                                .collect(),
                        );
                    }
                }
                Value::Array(
                    arr.iter()
                        .map(|v| Self::resolve_plugin_state_paths_impl(v, session_root))
                        .collect(),
                )
            }
            Value::Object(obj) => {
                let mut new_obj = serde_json::Map::new();
                for (k, v) in obj {
                    new_obj.insert(
                        k.clone(),
                        Self::resolve_plugin_state_paths_impl(v, session_root),
                    );
                }
                Value::Object(new_obj)
            }
            _ => value.clone(),
        }
    }

    fn resolve_bytes_paths(bytes: &[u8], session_root: &Path) -> Vec<u8> {
        if let Some(mapped) = Self::map_json_state_bytes(bytes, |value| {
            Self::resolve_plugin_state_paths_impl(value, session_root)
        }) {
            return mapped;
        }
        let mut result = bytes.to_vec();
        let mut offset = 0;
        while offset + 4 <= result.len() {
            if let Some((end, s)) = Self::read_utf8_string_from_bytes(&result, offset) {
                let resolved = Self::resolve_session_relative_path(session_root, &s);
                let resolved_str = resolved.to_string_lossy().to_string();
                if resolved_str != s {
                    let before = result.len();
                    result.splice(offset..end, resolved_str.bytes());
                    let after = result.len();
                    offset = end + after - before;
                    continue;
                }
                offset = end;
            } else {
                offset += 1;
            }
        }
        result
    }

    fn resolve_session_relative_path(session_root: &Path, path: &str) -> PathBuf {
        let p = PathBuf::from(path);
        if p.is_absolute() {
            return p;
        }
        let mut components = p.components();
        if matches!(components.next(), Some(Component::Normal(c)) if c == "data")
            && components.next().is_some()
        {
            session_root.join(&p)
        } else {
            // Only rewrite explicit data/ paths; leave other relative strings
            // (e.g. plugin-specific state markers) untouched.
            p
        }
    }

    fn resolve_session_external_path(session_root: &Path, path: &str) -> PathBuf {
        let p = PathBuf::from(path);
        if p.is_absolute() {
            p
        } else {
            session_root.join(&p)
        }
    }

    fn is_import_audio_path(path: &Path) -> bool {
        matches!(
            Self::file_extension_lower(path).as_deref(),
            Some("wav" | "flac" | "mp3" | "ogg")
        )
    }

    fn is_import_midi_path(path: &Path) -> bool {
        matches!(
            Self::file_extension_lower(path).as_deref(),
            Some("mid" | "midi")
        )
    }

    fn import_track_base_name(path: &Path) -> String {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Track")
            .trim();
        let candidate = Self::sanitize_peak_file_component(stem);
        if candidate.is_empty() {
            "Track".to_string()
        } else {
            candidate
        }
    }

    fn sanitize_generated_track_base_name(prompt: &str) -> String {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return "Generated".to_string();
        }
        let shortened = prompt.chars().take(32).collect::<String>();
        let candidate = Self::sanitize_peak_file_component(&shortened);
        if candidate.is_empty() {
            "Generated".to_string()
        } else {
            candidate
        }
    }

    fn generate_audio_tags_with_timing(
        tags: &str,
        bpm: f32,
        time_signature_num: u8,
        time_signature_denom: u8,
    ) -> String {
        let mut parts = tags
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        parts.push(format!("{:.0}bpm", bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM)));
        parts.push(format!(
            "{}/{} tempo signature",
            time_signature_num.max(1),
            time_signature_denom.max(1)
        ));
        parts.join(",")
    }

    fn unique_track_name(base: &str, used_names: &mut HashSet<String>) -> String {
        if !used_names.contains(base) {
            let candidate = base.to_string();
            used_names.insert(candidate.clone());
            return candidate;
        }
        for n in 2..=9_999 {
            let candidate = format!("{base}_{n}");
            if !used_names.contains(&candidate) {
                used_names.insert(candidate.clone());
                return candidate;
            }
        }
        let fallback = format!("{base}_import");
        used_names.insert(fallback.clone());
        fallback
    }

    fn unique_import_rel_path(
        session_root: &Path,
        subdir: &str,
        stem: &str,
        ext: &str,
    ) -> std::io::Result<String> {
        fs::create_dir_all(session_root.join(subdir))?;
        let clean_stem = Self::sanitize_peak_file_component(stem);
        let clean_ext = ext.trim_matches('.').to_ascii_lowercase();
        let mut index = 0usize;
        loop {
            let file_name = if index == 0 {
                format!("{clean_stem}.{clean_ext}")
            } else {
                format!("{clean_stem}_{index:03}.{clean_ext}")
            };
            let rel = format!("{subdir}/{file_name}");
            if !session_root.join(&rel).exists() {
                return Ok(rel);
            }
            index = index.saturating_add(1);
        }
    }

    async fn decode_audio_to_f32_interleaved_with_progress<F>(
        path: &Path,
        mut progress_callback: F,
    ) -> std::io::Result<(Vec<f32>, usize, u32)>
    where
        F: FnMut(f32),
    {
        let result = decode_audio_to_f32_interleaved_sync(path);
        progress_callback(1.0);
        result
    }

    async fn resample_audio_interleaved_with_progress<F>(
        samples: &[f32],
        channels: usize,
        from_rate: u32,
        to_rate: u32,
        mut progress_callback: F,
    ) -> std::io::Result<Vec<f32>>
    where
        F: FnMut(f32),
    {
        if from_rate == to_rate {
            progress_callback(1.0);
            return Ok(samples.to_vec());
        }

        use rubato::audioadapter_buffers::direct::SequentialSliceOfVecs;
        use rubato::{
            Async, FixedAsync, Resampler, SincInterpolationParameters, SincInterpolationType,
            WindowFunction,
        };

        let params = SincInterpolationParameters {
            f_cutoff: Some(0.95),
            interpolation: SincInterpolationType::Linear,
            oversampling_factor: 256,
            ..SincInterpolationParameters::new(256, WindowFunction::BlackmanHarris2)
        };

        progress_callback(0.1);

        let frames = samples.len() / channels.max(1);
        let mut resampler = Async::<f32>::new_sinc(
            to_rate as f64 / from_rate as f64,
            2.0,
            &params,
            frames.clamp(1, 8192),
            channels.max(1),
            FixedAsync::Input,
        )
        .map_err(|e| io::Error::other(format!("Failed to create resampler: {e}")))?;

        progress_callback(0.2);
        tokio::task::yield_now().await;

        let mut channel_buffers: Vec<Vec<f32>> = vec![Vec::with_capacity(frames); channels];

        if channels == 2 {
            channel_buffers[0].resize(frames, 0.0);
            channel_buffers[1].resize(frames, 0.0);
            let (first, rest) = channel_buffers.split_at_mut(1);
            let (second, _) = rest.split_at_mut(1);
            maolan_engine::simd::deinterleave_stereo(&mut first[0], &mut second[0], samples);
        } else {
            for (i, &sample) in samples.iter().enumerate() {
                channel_buffers[i % channels].push(sample);
            }
        }

        progress_callback(0.5);
        tokio::task::yield_now().await;

        let input = SequentialSliceOfVecs::new(&channel_buffers, channels.max(1), frames)
            .map_err(|e| io::Error::other(format!("Resampler input error: {e}")))?;
        let resampled = resampler
            .process_all(&input, frames, None)
            .map_err(|e| io::Error::other(format!("Resampling failed: {e}")))?;

        progress_callback(1.0);
        Ok(resampled.take_data())
    }

    async fn import_audio_to_session_wav_with_progress<F>(
        src_path: &Path,
        session_root: &Path,
        target_sample_rate: u32,
        mut progress_callback: F,
    ) -> std::io::Result<(String, usize, usize, ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        let stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let rel = Self::unique_import_rel_path(session_root, "audio", stem, "wav")?;
        let dst = session_root.join(&rel);

        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.6, Some("Decoding".to_string()));
            })
            .await?;

        progress_callback(0.6, None);
        tokio::task::yield_now().await;

        let final_samples = if sample_rate != target_sample_rate {
            let resample_msg = format!("Resampling {} Hz → {} Hz", sample_rate, target_sample_rate);
            Self::resample_audio_interleaved_with_progress(
                &samples,
                channels,
                sample_rate,
                target_sample_rate,
                |resample_progress| {
                    progress_callback(0.6 + resample_progress * 0.25, Some(resample_msg.clone()));
                },
            )
            .await?
        } else {
            samples
        };

        progress_callback(0.85, Some("Writing".to_string()));
        tokio::task::yield_now().await;

        Self::write_wav_f32(&dst, &final_samples, channels, target_sample_rate)?;

        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&dst)?;

        progress_callback(1.0, None);
        let frames = final_samples.len() / channels.max(1);
        Ok((rel, channels.max(1), frames.max(1), peaks))
    }

    fn timestretch_params(
        stretch_ratio: f32,
        sample_rate: u32,
        channels: usize,
        _formant_compensation: bool,
    ) -> io::Result<timestretch::SessionConfig> {
        if channels > 2 {
            return Err(io::Error::other(format!(
                "Time stretching supports mono or stereo clips, got {channels} channels"
            )));
        }

        let tempo = timestretch::DurationRatio::new(stretch_ratio.max(0.01) as f64)
            .map_err(|e| io::Error::other(format!("Invalid time stretch ratio: {e}")))?
            .tempo();
        Ok(timestretch::SessionConfig {
            source_sample_rate: sample_rate,
            output_sample_rate: sample_rate,
            channels: channels.max(1),
            parameters: timestretch::Parameters::keylock(tempo),
            ..timestretch::SessionConfig::default()
        })
    }

    fn fit_interleaved_frames(mut samples: Vec<f32>, channels: usize, frames: usize) -> Vec<f32> {
        let target_len = frames.saturating_mul(channels.max(1));
        samples.resize(target_len, 0.0);
        samples
    }

    async fn stretch_audio_clip_with_timestretch(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        stretch_ratio: f32,
    ) -> io::Result<(String, usize)> {
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |_| {}).await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples to stretch",
                clip_name
            )));
        }

        let start_idx = start_frame * channels;
        let end_idx = start_idx + segment_frames * channels;
        let segment_samples = &samples[start_idx..end_idx];
        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel =
            Self::unique_import_rel_path(session_root, "audio", &format!("{stem}_stretch"), "wav")?;
        let output_path = session_root.join(&output_rel);

        let params = Self::timestretch_params(stretch_ratio, sample_rate, channels, true)?;
        let stretched = timestretch::render(segment_samples, params)
            .map_err(|e| io::Error::other(format!("Failed to stretch audio clip: {e}")))?
            .samples;
        tokio::task::yield_now().await;
        Self::write_wav_f32(&output_path, &stretched, channels, sample_rate)?;

        let output_frames = stretched.len() / channels;
        Ok((output_rel, output_frames.max(1)))
    }

    /// Lazily initialize (once per process) and share the neural F0 detector.
    /// The FCPE model is downloaded on first use; failure is cached so the
    /// download/GPU error is reported without being retried every analysis.
    fn neural_pitch_detector() -> Result<std::sync::Arc<maolan_pitch::FcpeDetector>, String> {
        type SharedDetector = std::sync::Arc<maolan_pitch::FcpeDetector>;
        static DETECTOR: std::sync::OnceLock<
            std::sync::Mutex<Option<Result<SharedDetector, String>>>,
        > = std::sync::OnceLock::new();
        let mutex = DETECTOR.get_or_init(|| std::sync::Mutex::new(None));
        let mut slot = mutex.lock().map_err(|err| err.to_string())?;
        if let Some(result) = &*slot {
            return result.clone();
        }
        let result = (|| {
            let cache_dir = dirs::data_local_dir()
                .ok_or_else(|| "no local data directory".to_string())?
                .join("maolan")
                .join("models");
            let bpk = maolan_pitch::ensure_fcpe_model(&cache_dir).map_err(|e| format!("{e:#}"))?;
            let weights = maolan_pitch::load_fcpe_weights(&bpk).map_err(|e| format!("{e:#}"))?;
            Ok(std::sync::Arc::new(maolan_pitch::FcpeDetector::new(
                weights,
            )))
        })();
        *slot = Some(result.clone());
        result
    }

    /// Convert FCPE frames into the classic detector's point format: one point
    /// per voiced frame, unvoiced frames become gaps. Frame timestamps are
    /// already in source-rate samples (maolan-pitch rescales them).
    fn fcpe_frames_to_pitch_points(
        frames: Vec<maolan_pitch::F0Frame>,
    ) -> Vec<PitchCorrectionPoint> {
        frames
            .iter()
            .enumerate()
            .filter_map(|(index, frame)| {
                let frequency = frame.frequency?;
                let midi_pitch = 69.0 + 12.0 * (frequency / 440.0).log2();
                if !midi_pitch.is_finite() {
                    return None;
                }
                let clamped = midi_pitch.clamp(0.0, f32::from(PITCH_MAX) + 0.999);
                let length_samples = frames
                    .get(index + 1)
                    .map(|next| next.time_samples.saturating_sub(frame.time_samples))
                    .unwrap_or(1)
                    .max(1);
                Some(PitchCorrectionPoint {
                    start_sample: frame.time_samples,
                    length_samples,
                    detected_midi_pitch: clamped,
                    target_midi_pitch: clamped,
                    // FCPE confidence spans roughly 0.05..0.9 on voiced
                    // frames; the classic clarity is 0..1 as well.
                    clarity: frame.confidence.clamp(0.0, 1.0),
                })
            })
            .collect()
    }

    async fn analyze_audio_clip_pitch_correction<F>(
        src_path: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        frame_likeness: f32,
        detector: maolan_engine::message::PitchCorrectionDetector,
        mut progress_callback: F,
    ) -> io::Result<PitchCorrectionData>
    where
        F: FnMut(f32, Option<String>),
    {
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.55, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames < 256 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for pitch analysis",
                clip_name
            )));
        }

        let mut mono = Vec::with_capacity(segment_frames);
        for frame_idx in 0..segment_frames {
            let base = (start_frame + frame_idx) * channels;
            let sample = (0..channels)
                .map(|channel| samples[base + channel])
                .sum::<f32>()
                / channels as f32;
            mono.push(sample);
        }
        progress_callback(0.60, Some("Preparing analysis".to_string()));

        let analysis_size = 2048usize.min(mono.len().next_power_of_two() / 2).max(256);
        let analysis_size = analysis_size.min(mono.len());
        let analysis_size = analysis_size
            .next_power_of_two()
            .min(mono.len().next_power_of_two());
        let analysis_size = analysis_size.min(mono.len());
        let analysis_size = analysis_size.clamp(256, 4096);
        if mono.len() < analysis_size {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for pitch analysis",
                clip_name
            )));
        }
        let hop_size = (analysis_size / 4).max(64);
        let detected: Vec<PitchCorrectionPoint> = match detector {
            maolan_engine::message::PitchCorrectionDetector::Neural => {
                progress_callback(0.60, Some("Loading pitch model".to_string()));
                let neural = Self::neural_pitch_detector().map_err(io::Error::other)?;
                let frames = neural.detect_f0(&mono, sample_rate, |detect_progress| {
                    progress_callback(
                        0.60 + detect_progress.clamp(0.0, 1.0) * 0.40,
                        Some("Detecting pitch".to_string()),
                    );
                });
                let points = Self::fcpe_frames_to_pitch_points(frames);
                if points.is_empty() {
                    return Err(io::Error::other(format!(
                        "No stable pitch detected in '{}'",
                        clip_name
                    )));
                }
                points
            }
            maolan_engine::message::PitchCorrectionDetector::Classic => {
                let padding = analysis_size / 2;
                let mut detector = McLeodDetector::new(analysis_size, padding);
                let mut detected = Vec::<PitchCorrectionPoint>::new();
                let mut cursor = 0usize;
                let total_windows =
                    ((mono.len().saturating_sub(analysis_size)) / hop_size).max(1) + 1;
                let mut window_index = 0usize;
                while cursor + analysis_size <= mono.len() {
                    let window: Vec<f64> = mono[cursor..cursor + analysis_size]
                        .iter()
                        .map(|sample| *sample as f64)
                        .collect();
                    if let Some(pitch) =
                        detector.get_pitch(&window, sample_rate as usize, 5.0f64, 0.7f64)
                        && pitch.frequency.is_finite()
                        && pitch.frequency > 0.0
                    {
                        let midi_pitch = 69.0 + 12.0 * (pitch.frequency as f32 / 440.0).log2();
                        if midi_pitch.is_finite() {
                            detected.push(PitchCorrectionPoint {
                                start_sample: cursor,
                                length_samples: hop_size
                                    .min(mono.len().saturating_sub(cursor))
                                    .max(1),
                                detected_midi_pitch: midi_pitch
                                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999),
                                target_midi_pitch: midi_pitch
                                    .clamp(0.0, f32::from(PITCH_MAX) + 0.999),
                                clarity: pitch.clarity as f32,
                            });
                        }
                    }
                    window_index = window_index.saturating_add(1);
                    let analysis_progress = window_index as f32 / total_windows as f32;
                    progress_callback(
                        0.60 + analysis_progress.clamp(0.0, 1.0) * 0.40,
                        Some("Detecting pitch".to_string()),
                    );
                    cursor = cursor.saturating_add(hop_size);
                }
                detected
            }
        };
        if detected.is_empty() {
            return Err(io::Error::other(format!(
                "No stable pitch detected in '{}'",
                clip_name
            )));
        }
        let frame_likeness = frame_likeness.clamp(0.05, 2.0);
        let raw_points = detected;
        let points =
            Self::merge_adjacent_pitch_fragments(raw_points.clone(), frame_likeness, hop_size);
        Ok(PitchCorrectionData {
            track_idx: String::new(),
            clip_index: 0,
            clip_name: clip_name.to_string(),
            clip_length_samples: length.max(1),
            frame_likeness,
            raw_points,
            points,
        })
    }

    fn regroup_pitch_correction_frames(
        pitch_correction: &mut PitchCorrectionData,
        frame_likeness: f32,
    ) {
        let clamped = frame_likeness.clamp(0.05, 2.0);
        let max_gap_samples = pitch_correction
            .raw_points
            .iter()
            .map(|point| point.length_samples)
            .min()
            .unwrap_or(1)
            .max(1);
        pitch_correction.frame_likeness = clamped;
        pitch_correction.points = Self::merge_adjacent_pitch_fragments(
            pitch_correction.raw_points.clone(),
            clamped,
            max_gap_samples,
        );
    }

    fn merge_adjacent_pitch_fragments(
        mut points: Vec<PitchCorrectionPoint>,
        max_pitch_delta: f32,
        max_gap_samples: usize,
    ) -> Vec<PitchCorrectionPoint> {
        if points.len() <= 1 {
            return points;
        }
        points.sort_by_key(|point| point.start_sample);
        let mut merged = Vec::with_capacity(points.len());
        let mut points_iter = points.into_iter();
        let Some(mut current) = points_iter.next() else {
            return merged;
        };
        let mut reference_detected = current.detected_midi_pitch;
        let mut reference_target = current.target_midi_pitch;

        for point in points_iter {
            let current_end = current.start_sample.saturating_add(current.length_samples);
            let gap = point.start_sample.saturating_sub(current_end);
            let detected_delta = (reference_detected - point.detected_midi_pitch).abs();
            let target_delta = (reference_target - point.target_midi_pitch).abs();

            if gap <= max_gap_samples
                && detected_delta <= max_pitch_delta
                && target_delta <= max_pitch_delta
            {
                let left_weight = (current.length_samples as f32) * current.clarity.max(0.05);
                let right_weight = (point.length_samples as f32) * point.clarity.max(0.05);
                let total_weight = (left_weight + right_weight).max(f32::EPSILON);
                let merged_end = point.start_sample.saturating_add(point.length_samples);
                current.length_samples = merged_end.saturating_sub(current.start_sample);
                current.detected_midi_pitch = ((current.detected_midi_pitch * left_weight)
                    + (point.detected_midi_pitch * right_weight))
                    / total_weight;
                current.target_midi_pitch = ((current.target_midi_pitch * left_weight)
                    + (point.target_midi_pitch * right_weight))
                    / total_weight;
                current.clarity = ((current.clarity * left_weight)
                    + (point.clarity * right_weight))
                    / total_weight;
            } else {
                merged.push(current);
                reference_detected = point.detected_midi_pitch;
                reference_target = point.target_midi_pitch;
                current = point;
            }
        }

        merged.push(current);
        merged
    }

    /// Lazily initialize (once per process) and share the neural vocoder used
    /// for resynthesis renders. The model is downloaded on first use.
    fn neural_vocoder() -> Result<std::sync::Arc<maolan_pitch::PcNsfHifiGan>, String> {
        type SharedVocoder = std::sync::Arc<maolan_pitch::PcNsfHifiGan>;
        static VOCODER: std::sync::OnceLock<
            std::sync::Mutex<Option<Result<SharedVocoder, String>>>,
        > = std::sync::OnceLock::new();
        let mutex = VOCODER.get_or_init(|| std::sync::Mutex::new(None));
        let mut slot = mutex.lock().map_err(|err| err.to_string())?;
        if let Some(result) = &*slot {
            return result.clone();
        }
        let result = (|| {
            let cache_dir = dirs::data_local_dir()
                .ok_or_else(|| "no local data directory".to_string())?
                .join("maolan")
                .join("models");
            let bpk = maolan_pitch::ensure_pc_nsf_hifigan_model(&cache_dir)
                .map_err(|e| format!("{e:#}"))?;
            let weights =
                maolan_pitch::load_pc_nsf_hifigan_weights(&bpk).map_err(|e| format!("{e:#}"))?;
            Ok(std::sync::Arc::new(maolan_pitch::PcNsfHifiGan::new(
                weights,
            )))
        })();
        *slot = Some(result.clone());
        result
    }

    /// Render pitch correction by neural resynthesis (PC-NSF-HiFiGAN): the
    /// clip's mel spectrogram carries the timbre, the edited target pitches
    /// become the sung f0 contour. Unvoiced gaps hold the surrounding target
    /// pitch (the vocoder has no unvoiced state). Output is always 44.1 kHz
    /// mono, written as the clip's pitch-correction preview.
    #[allow(clippy::too_many_arguments)]
    async fn render_audio_clip_pitch_correction_with_vocoder<F>(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        points: &[PitchCorrectionPoint],
        mut progress_callback: F,
    ) -> io::Result<(String, usize, crate::state::ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        const VOCODER_SAMPLE_RATE: u32 = 44_100;
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.45, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples for pitch correction",
                clip_name
            )));
        }
        let mono: Vec<f32> = (0..segment_frames)
            .map(|frame_idx| {
                let base = (start_frame + frame_idx) * channels;
                (0..channels)
                    .map(|channel| samples[base + channel])
                    .sum::<f32>()
                    / channels as f32
            })
            .collect();
        progress_callback(0.50, Some("Preparing source".to_string()));
        tokio::task::yield_now().await;

        let mono = maolan_pitch::resample::resample_to(&mono, sample_rate, VOCODER_SAMPLE_RATE)
            .map_err(|e| io::Error::other(format!("Failed to resample for resynthesis: {e:#}")))?;
        let mel = maolan_pitch::vmel::wav_to_mel(&mono);
        if mel.is_empty() {
            return Err(io::Error::other(format!(
                "Audio clip '{}' is too short for resynthesis",
                clip_name
            )));
        }
        progress_callback(0.60, Some("Synthesizing".to_string()));
        tokio::task::yield_now().await;

        let mut sorted: Vec<&PitchCorrectionPoint> = points.iter().collect();
        sorted.sort_by_key(|point| point.start_sample);
        let scale = sample_rate as f64 / VOCODER_SAMPLE_RATE as f64;
        let midi_to_hz =
            |midi: f32| 440.0 * 2.0_f32.powf((midi.clamp(0.0, f32::from(PITCH_MAX)) - 69.0) / 12.0);
        let fallback = sorted
            .first()
            .map(|point| midi_to_hz(point.target_midi_pitch))
            .unwrap_or(220.0);
        let mut f0_hz = Vec::with_capacity(mel.len());
        let mut current = fallback;
        let mut point_idx = 0usize;
        for frame in 0..mel.len() {
            let t_src = ((frame * 512) as f64 * scale) as usize;
            while point_idx < sorted.len()
                && t_src
                    >= sorted[point_idx]
                        .start_sample
                        .saturating_add(sorted[point_idx].length_samples)
            {
                point_idx = point_idx.saturating_add(1);
            }
            if let Some(point) = sorted.get(point_idx)
                && t_src >= point.start_sample
            {
                current = midi_to_hz(point.target_midi_pitch);
            }
            f0_hz.push(current.max(1.0));
        }

        let vocoder = Self::neural_vocoder().map_err(io::Error::other)?;
        let rendered = vocoder.synthesize(&mel, &f0_hz);
        if rendered.is_empty() {
            return Err(io::Error::other(format!(
                "Resynthesis produced no audio for '{clip_name}'"
            )));
        }
        progress_callback(0.90, Some("Writing preview".to_string()));

        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel = Self::unique_import_rel_path(
            session_root,
            "audio",
            &format!("{stem}_resynthesized"),
            "wav",
        )?;
        let output_path = session_root.join(&output_rel);
        Self::write_wav_f32(&output_path, &rendered, 1, VOCODER_SAMPLE_RATE)?;
        let output_frames = rendered.len();
        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&output_path)?;
        progress_callback(1.0, Some("Complete".to_string()));
        Ok((output_rel, output_frames.max(1), peaks))
    }

    #[allow(clippy::too_many_arguments)]
    async fn render_audio_clip_pitch_correction_with_timestretch<F>(
        src_path: &Path,
        session_root: &Path,
        clip_name: &str,
        offset: usize,
        length: usize,
        points: &[PitchCorrectionPoint],
        inertia_ms: u16,
        formant_compensation: bool,
        mut progress_callback: F,
    ) -> io::Result<(String, usize, crate::state::ClipPeaks)>
    where
        F: FnMut(f32, Option<String>),
    {
        let (samples, channels, sample_rate) =
            Self::decode_audio_to_f32_interleaved_with_progress(src_path, |decode_progress| {
                progress_callback(decode_progress * 0.45, Some("Decoding".to_string()));
            })
            .await?;
        let channels = channels.max(1);
        let total_frames = samples.len() / channels;
        let start_frame = offset.min(total_frames);
        let segment_frames = length.max(1).min(total_frames.saturating_sub(start_frame));
        if segment_frames == 0 {
            return Err(io::Error::other(format!(
                "Audio clip '{}' has no available source samples for pitch correction",
                clip_name
            )));
        }
        let start_idx = start_frame * channels;
        let end_idx = start_idx + segment_frames * channels;
        let segment_samples = &samples[start_idx..end_idx];
        progress_callback(0.50, Some("Preparing source".to_string()));
        tokio::task::yield_now().await;

        let stem = Path::new(clip_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("audio");
        let output_rel = Self::unique_import_rel_path(
            session_root,
            "audio",
            &format!("{stem}_pitch_corrected"),
            "wav",
        )?;
        let output_path = session_root.join(&output_rel);

        let mut pitch_events = Vec::new();
        if points.is_empty() {
            pitch_events.push((0, 0.0));
        } else {
            let mut sorted_points = points.to_vec();
            sorted_points.sort_by_key(|point| point.start_sample);
            let inertia_frames = ((sample_rate as u64 * inertia_ms as u64) / 1000) as usize;
            let mut previous_shift =
                sorted_points[0].target_midi_pitch - sorted_points[0].detected_midi_pitch;
            if sorted_points[0].start_sample > 0 {
                pitch_events.push((0, previous_shift));
            }
            for point in sorted_points {
                let start_sample = point.start_sample.min(segment_frames.saturating_sub(1));
                let target_shift = point.target_midi_pitch - point.detected_midi_pitch;
                if inertia_frames == 0 || (target_shift - previous_shift).abs() <= f32::EPSILON {
                    pitch_events.push((start_sample, target_shift));
                } else {
                    pitch_events.push((start_sample, previous_shift));
                    let glide_end = start_sample
                        .saturating_add(inertia_frames)
                        .min(segment_frames.saturating_sub(1));
                    if glide_end > start_sample {
                        pitch_events.push((glide_end, target_shift));
                    } else {
                        pitch_events.push((start_sample, target_shift));
                    }
                }
                previous_shift = target_shift;
            }
        }

        pitch_events.sort_by_key(|(sample, _)| *sample);
        pitch_events.dedup_by_key(|(sample, _)| *sample);
        if pitch_events.first().is_none_or(|(sample, _)| *sample != 0) {
            pitch_events.insert(0, (0, 0.0));
        }
        progress_callback(0.60, Some("Rendering".to_string()));
        tokio::task::yield_now().await;

        let base_params =
            Self::timestretch_params(1.0, sample_rate, channels, formant_compensation)?;
        let mut rendered = Vec::with_capacity(segment_samples.len());
        for (index, (event_start, semitones)) in pitch_events.iter().copied().enumerate() {
            let event_end = pitch_events
                .get(index + 1)
                .map(|(sample, _)| *sample)
                .unwrap_or(segment_frames)
                .min(segment_frames);
            if event_end <= event_start {
                continue;
            }
            let chunk_start = event_start * channels;
            let chunk_frames = event_end - event_start;
            let chunk_end = chunk_start + chunk_frames * channels;
            let chunk = &segment_samples[chunk_start..chunk_end];
            let corrected = if semitones.abs() <= f32::EPSILON {
                chunk.to_vec()
            } else {
                let pitch_factor = 2.0_f64.powf(semitones as f64 / 12.0);
                let mut params = base_params.clone();
                params.parameters.pitch = timestretch::PitchRatio::new(pitch_factor)
                    .map_err(|e| io::Error::other(format!("Invalid pitch ratio: {e}")))?;
                timestretch::render(chunk, params)
                    .map_err(|e| {
                        io::Error::other(format!("Failed to render pitch correction: {e}"))
                    })?
                    .samples
            };
            rendered.extend(Self::fit_interleaved_frames(
                corrected,
                channels,
                chunk_frames,
            ));
        }

        Self::write_wav_f32(&output_path, &rendered, channels, sample_rate)?;
        let output_frames = rendered.len() / channels;
        progress_callback(0.95, Some("Calculating peaks".to_string()));
        tokio::task::yield_now().await;
        let peaks = Self::compute_audio_clip_peaks(&output_path)?;
        progress_callback(1.0, Some("Complete".to_string()));
        Ok((output_rel, output_frames.max(1), peaks))
    }

    fn write_export_audio(req: ExportWriteRequest<'_>) -> io::Result<()> {
        let export_path = req.export_path;
        let tmp_path = export_path.with_extension(format!(
            "{}.tmp",
            export_path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("export")
        ));
        let format = Self::export_format_to_engine(req.format, req.bit_depth);
        let dither = Self::export_dither_to_engine(req.dither);
        let result = maolan_engine::audio_codec::encode_audio_to_file(
            &tmp_path,
            req.mixed_buffer,
            req.output_channels.max(1),
            req.sample_rate as u32,
            format,
            dither,
        );
        if result.is_ok() {
            fs::rename(&tmp_path, export_path)?;
        }
        result
    }

    fn export_format_to_engine(
        format: ExportFormat,
        bit_depth: ExportBitDepth,
    ) -> AudioEncodeFormat {
        match format {
            ExportFormat::Wav => AudioEncodeFormat::Wav(Self::export_bit_depth_to_wav(bit_depth)),
            ExportFormat::Flac => {
                AudioEncodeFormat::Flac(Self::export_bit_depth_to_flac_bits(bit_depth))
            }
            ExportFormat::Ogg => {
                AudioEncodeFormat::OggFlac(Self::export_bit_depth_to_flac_bits(bit_depth))
            }
            ExportFormat::Mp3 => AudioEncodeFormat::Mp3,
        }
    }

    fn export_bit_depth_to_wav(bit_depth: ExportBitDepth) -> WavBitDepth {
        match bit_depth {
            ExportBitDepth::Int16 => WavBitDepth::Int16,
            ExportBitDepth::Int24 => WavBitDepth::Int24,
            ExportBitDepth::Int32 => WavBitDepth::Int32,
            ExportBitDepth::Float32 => WavBitDepth::Float32,
        }
    }

    fn export_bit_depth_to_flac_bits(bit_depth: ExportBitDepth) -> u16 {
        match bit_depth {
            ExportBitDepth::Int16 => 16,
            ExportBitDepth::Int24 => 24,
            ExportBitDepth::Int32 => 32,
            ExportBitDepth::Float32 => 24,
        }
    }

    fn export_dither_to_engine(dither: ExportDither) -> AudioDither {
        match dither {
            ExportDither::None => AudioDither::None,
            ExportDither::Rectangular => AudioDither::Rectangular,
            ExportDither::Triangular => AudioDither::Triangular,
        }
    }

    fn measure_lufs_and_true_peak(
        samples: &[f32],
        channels: usize,
        sample_rate: i32,
    ) -> io::Result<(f32, f32)> {
        let mut meter = EbuR128::new(
            channels as u32,
            sample_rate as u32,
            LoudnessMode::I | LoudnessMode::TRUE_PEAK,
        )
        .map_err(|e| io::Error::other(format!("Failed to initialize loudness meter: {e}")))?;
        meter
            .add_frames_f32(samples)
            .map_err(|e| io::Error::other(format!("Loudness analysis failed: {e}")))?;
        let lufs = meter
            .loudness_global()
            .map_err(|e| io::Error::other(format!("Failed to get integrated loudness: {e}")))?
            as f32;
        if !lufs.is_finite() {
            Err(io::Error::other("Integrated loudness is not finite"))
        } else {
            let mut tp = 0.0_f32;
            for ch in 0..channels as u32 {
                let p = meter
                    .true_peak(ch)
                    .map_err(|e| io::Error::other(format!("Failed to get true peak: {e}")))?
                    as f32;
                tp = tp.max(p);
            }
            Ok((lufs, tp))
        }
    }

    fn apply_export_normalization(
        mixed_buffer: &mut [f32],
        params: ExportNormalizeParams,
    ) -> io::Result<()> {
        match params.mode {
            ExportNormalizeMode::Peak => {
                let peak = maolan_engine::simd::peak_abs(mixed_buffer);
                if peak > 0.0 {
                    let target_amp = 10.0_f32.powf(params.target_dbfs / 20.0).clamp(0.0, 1.0);
                    let gain = target_amp / peak;
                    maolan_engine::simd::mul_inplace(mixed_buffer, gain);
                }
            }
            ExportNormalizeMode::Loudness => {
                let (measured_lufs, measured_tp_amp) = Self::measure_lufs_and_true_peak(
                    mixed_buffer,
                    params.output_channels,
                    params.sample_rate,
                )?;
                let gain_loudness_db = params.target_lufs - measured_lufs;
                let gain_loudness = 10.0_f32.powf(gain_loudness_db / 20.0);

                let ceiling_amp = 10.0_f32.powf(params.true_peak_dbtp / 20.0).clamp(0.0, 1.0);
                let gain_tp = if measured_tp_amp > 0.0 {
                    ceiling_amp / measured_tp_amp
                } else {
                    gain_loudness
                };

                let applied_gain = if params.tp_limiter {
                    gain_loudness
                } else {
                    gain_loudness.min(gain_tp)
                };

                maolan_engine::simd::mul_inplace(mixed_buffer, applied_gain);

                if params.tp_limiter {
                    let predicted_tp = measured_tp_amp * applied_gain;
                    if predicted_tp > ceiling_amp && ceiling_amp > 0.0 {
                        maolan_engine::simd::clamp_inplace(mixed_buffer, -ceiling_amp, ceiling_amp);
                    }
                }
            }
        }
        Ok(())
    }

    fn mix_track_clips_to_channels(
        clips: &[crate::state::AudioClip],
        session_root: &Path,
        total_length: usize,
        output_channels: usize,
        level_db: f32,
        balance: f32,
        apply_fader: bool,
    ) -> io::Result<Vec<f32>> {
        let output_channels = output_channels.max(1);
        let mut mixed = vec![0.0_f32; total_length * output_channels];
        let channel_gains = if apply_fader {
            let level_amp = 10.0_f32.powf(level_db / 20.0);
            if output_channels == 2 {
                vec![
                    if balance <= 0.0 {
                        level_amp
                    } else {
                        level_amp * (1.0 - balance)
                    },
                    if balance >= 0.0 {
                        level_amp
                    } else {
                        level_amp * (1.0 + balance)
                    },
                ]
            } else {
                vec![level_amp; output_channels]
            }
        } else {
            vec![1.0; output_channels]
        };

        for clip in clips {
            let clip_path = if std::path::PathBuf::from(&clip.name).is_absolute() {
                std::path::PathBuf::from(&clip.name)
            } else {
                session_root.join(&clip.name)
            };
            let (samples, clip_channels, _) = decode_audio_to_f32_interleaved_sync(&clip_path)
                .map_err(|e| {
                    io::Error::other(format!(
                        "Failed to decode audio '{}': {}",
                        clip_path.display(),
                        e
                    ))
                })?;
            if samples.is_empty() {
                continue;
            }
            let clip_frames = samples.len() / clip_channels;
            let start_frame = clip.start;
            let offset_frame = clip.offset;
            let length_frames = clip.length.min(clip_frames.saturating_sub(offset_frame));

            for frame_idx in 0..length_frames {
                let src_frame = offset_frame + frame_idx;
                let dst_frame = start_frame + frame_idx;
                if dst_frame >= total_length {
                    break;
                }
                let src_idx = src_frame * clip_channels;
                if src_idx + clip_channels > samples.len() {
                    break;
                }
                let dst_idx = dst_frame * output_channels;
                for out_ch in 0..output_channels {
                    let source_sample = if clip_channels == 1 {
                        samples[src_idx]
                    } else {
                        let source_ch = out_ch.min(clip_channels.saturating_sub(1));
                        samples[src_idx + source_ch]
                    };
                    mixed[dst_idx + out_ch] += source_sample * channel_gains[out_ch];
                }
            }
        }

        Ok(mixed)
    }

    fn crop_export_range(
        buffer: &[f32],
        source_start: usize,
        source_end: usize,
        output_channels: usize,
    ) -> Vec<f32> {
        let output_channels = output_channels.max(1);
        let length = source_end.saturating_sub(source_start);
        let mut cropped = vec![0.0; length * output_channels];
        let source_frames = buffer.len() / output_channels;
        let copy_start = source_start.min(source_frames);
        let copy_end = source_end.min(source_frames);
        if copy_end > copy_start {
            let copy_frames = copy_end - copy_start;
            let source_offset = copy_start * output_channels;
            let destination_offset = (copy_start - source_start) * output_channels;
            cropped[destination_offset..destination_offset + copy_frames * output_channels]
                .copy_from_slice(
                    &buffer[source_offset..source_offset + copy_frames * output_channels],
                );
        }
        cropped
    }

    /// Whether `folder_name` has a soloed track anywhere in its subtree,
    /// walking parent chains. Mirrors the engine's `folder_has_soloed_descendant`
    /// (topology.rs) so stem export produces folder stems exactly for the
    /// folders that sound during playback.
    fn folder_has_soloed_descendant(
        folder_name: &str,
        parent_of: &HashMap<String, Option<String>>,
        soloed_names: &HashSet<String>,
    ) -> bool {
        soloed_names.iter().any(|soloed| {
            let mut current = parent_of.get(soloed).and_then(|parent| parent.as_deref());
            while let Some(parent) = current {
                if parent == folder_name {
                    return true;
                }
                current = parent_of.get(parent).and_then(|p| p.as_deref());
            }
            false
        })
    }

    /// Map an export render progress (0..1) to the playhead so the GUI
    /// shows where the export currently is. Stems render the range linearly
    /// (the engine pass is sample-ordered); mixdown maps the track-mixing
    /// phase (0.1..0.8 of the overall progress) onto the range.
    /// Only reported progress moves the playhead: offline rendering can run
    /// faster or slower than playback, or stall while encoding.
    pub(super) fn update_export_playhead(&mut self, progress: f32) {
        let Some((start, end)) = self.transfer.export_playhead_range else {
            return;
        };
        // The engine is suspended during the offline render; any leftover
        // playing/paused state would fight the export-driven position.
        self.transport.playing = false;
        self.transport.paused = false;
        self.transport.last_playback_tick = None;
        self.transport.pending_transport_position = None;
        let span = (end - start) as f64;
        let phase = if matches!(
            self.transfer.export_render_mode,
            crate::message::ExportRenderMode::Mixdown
        ) {
            // The mixdown mixes every track across the full range, so only
            // its track-mixing phase maps to a position.
            ((f64::from(progress) - 0.1) / 0.7).clamp(0.0, 1.0)
        } else {
            f64::from(progress).clamp(0.0, 1.0)
        };
        let sample = (start as f64 + phase * span).min(end as f64);
        self.transport.transport_samples = sample;
    }

    /// Whether the export playhead currently drives `transport_samples`.
    pub(super) fn export_playhead_active(&self) -> bool {
        self.transfer.export_playhead_range.is_some()
    }

    /// Stop driving the playhead from export progress and restore the
    /// transport position the user had before the export started.
    pub(super) fn finish_export_playhead(&mut self) {
        self.transfer.export_playhead_range = None;
        if let Some(resume) = self.transfer.export_resume_sample.take() {
            self.transport.transport_samples = resume;
        }
    }

    /// Latest clip end across the session, the export's "All" range end.
    pub(super) fn session_content_end_sample(&self) -> usize {
        self.state
            .read()
            .expect("state lock poisoned")
            .tracks
            .iter()
            .flat_map(|track| track.audio.clips.iter())
            .map(|clip| clip.start.saturating_add(clip.length))
            .max()
            .unwrap_or(0)
    }

    /// Latest clip end across a folder's own clips and all of its
    /// descendants' clips. Folder tracks hold no clips themselves, so a
    /// folder bounce sized from its own clips alone would collapse to a
    /// single silent frame.
    fn folder_content_length(folder: &ExportTrackData, tracks: &[ExportTrackData]) -> usize {
        let mut children_map: HashMap<String, Vec<String>> = HashMap::new();
        for track in tracks {
            if let Some(parent) = track.parent_track.as_deref() {
                children_map
                    .entry(parent.to_string())
                    .or_default()
                    .push(track.name.clone());
            }
        }
        let clip_end = |clips: &[crate::state::AudioClip]| {
            clips
                .iter()
                .map(|clip| clip.start.saturating_add(clip.length))
                .max()
                .unwrap_or(0)
        };
        let mut max_end = clip_end(&folder.clips);
        let mut visited = HashSet::new();
        let mut stack: Vec<&str> = vec![folder.name.as_str()];
        while let Some(name) = stack.pop() {
            let Some(children) = children_map.get(name) else {
                continue;
            };
            for child in children {
                if !visited.insert(child.clone()) {
                    continue;
                }
                if let Some(track) = tracks.iter().find(|track| track.name == *child) {
                    max_end = max_end.max(clip_end(&track.clips));
                }
                stack.push(child);
            }
        }
        max_end
    }

    /// Read a headerless little-endian f32 stream written by the engine's
    /// single-pass stems bounce.
    /// Compute which hw:out ports a track's output port reaches, following
    /// track-to-track and folder routing. This mirrors the engine's routing
    /// enough to make the offline export sound like the live playback.
    fn reachable_hw_out_ports(
        track_name: &str,
        source_port: usize,
        connections: &[crate::state::Connection],
        tracks: &HashMap<String, ExportTrackData>,
        visited: &mut HashSet<(String, usize)>,
    ) -> Vec<usize> {
        if !visited.insert((track_name.to_string(), source_port)) {
            return Vec::new();
        }
        let mut result = Vec::new();
        // Implicit routing: child tracks feed their parent folder's outputs
        // one-to-one when channel counts match. The engine creates these
        // AudioIO connections automatically and does not store them in the
        // session's connection list.
        if let Some(parent_name) = tracks.get(track_name).and_then(|t| t.parent_track.as_ref())
            && let Some(parent) = tracks.get(parent_name)
            && parent.is_folder
            && source_port < parent.output_ports
        {
            result.extend(Self::reachable_hw_out_ports(
                parent_name,
                source_port,
                connections,
                tracks,
                visited,
            ));
        }
        for conn in connections {
            if conn.kind != Kind::Audio {
                continue;
            }
            if conn.from_track != track_name || conn.from_port != source_port {
                continue;
            }
            if conn.to_track == "hw:out" {
                result.push(conn.to_port);
                continue;
            }
            let Some(dest) = tracks.get(&conn.to_track) else {
                continue;
            };
            let is_child_to_folder = dest.is_folder
                && dest
                    .parent_track
                    .as_ref()
                    .is_some_and(|parent| parent == track_name);
            if dest.is_folder {
                if is_child_to_folder {
                    // child track -> folder output: continue from that folder output.
                    result.extend(Self::reachable_hw_out_ports(
                        &conn.to_track,
                        conn.to_port,
                        connections,
                        tracks,
                        visited,
                    ));
                } else {
                    // external source -> folder input: folder sums inputs to all outputs.
                    for out_port in 0..dest.output_ports {
                        result.extend(Self::reachable_hw_out_ports(
                            &conn.to_track,
                            out_port,
                            connections,
                            tracks,
                            visited,
                        ));
                    }
                }
            } else {
                // Normal track: input port routes to the same output port.
                let out_port = conn.to_port.min(dest.output_ports.saturating_sub(1));
                result.extend(Self::reachable_hw_out_ports(
                    &conn.to_track,
                    out_port,
                    connections,
                    tracks,
                    visited,
                ));
            }
        }
        result.sort_unstable();
        result.dedup();
        result
    }

    async fn export_session<F>(
        options: &ExportSessionOptions,
        cancel: &Arc<AtomicBool>,
        bounce_notify: Option<Arc<tokio::sync::Notify>>,
        mut progress_callback: F,
    ) -> std::io::Result<()>
    where
        F: FnMut(f32, Option<String>),
    {
        let export_path = options.export_path.as_path();
        let sample_rate = options.sample_rate;
        let export_formats = options.formats.clone();
        let bit_depth = options.bit_depth;
        let dither = options.dither;
        let realtime_fallback = options.realtime_fallback;
        let normalize = options.normalize;
        let normalize_target_dbfs = options.normalize_target_dbfs;
        let normalize_mode = options.normalize_mode;
        let normalize_target_lufs = options.normalize_target_lufs;
        let normalize_true_peak_dbtp = options.normalize_true_peak_dbtp;
        let normalize_tp_limiter = options.normalize_tp_limiter;
        let master_limiter = options.master_limiter;
        let master_limiter_ceiling_dbtp = options.master_limiter_ceiling_dbtp;
        let render_mode = options.render_mode;
        let selected_hw_out_ports = options.selected_hw_out_ports.clone();
        let state = options.state.clone();
        let session_root = options.session_root.as_path();

        progress_callback(0.0, Some("Analyzing tracks".to_string()));
        tokio::task::yield_now().await;

        let (mut tracks, connections, total_length, selected_tracks) = {
            let state = state.read().expect("state lock poisoned");
            let mut max_length = 0_usize;
            let tracks_data: Vec<_> = state
                .tracks
                .iter()
                .map(|track| {
                    let mut track_max = 0_usize;
                    for clip in &track.audio.clips {
                        let clip_end = clip.start + clip.length;
                        track_max = track_max.max(clip_end);
                    }
                    max_length = max_length.max(track_max);
                    ExportTrackData {
                        name: track.name.clone(),
                        level: track.level,
                        balance: track.balance,
                        muted: track.muted,
                        soloed: track.soloed,
                        output_ports: track.audio.outs.max(1),
                        is_folder: track.is_folder,
                        parent_track: track.parent_track.clone(),
                        clips: track.audio.clips.clone(),
                    }
                })
                .collect();
            (
                tracks_data,
                state.connections.clone(),
                max_length,
                options.selected_tracks.clone(),
            )
        };

        {
            let mut handles = Vec::new();
            // Resynthesized clips already have their corrected audio rendered
            // as the preview; export it directly instead of re-rendering with
            // timestretch. Applied after the render handles complete.
            let mut direct_previews: Vec<(usize, usize, String, usize)> = Vec::new();
            for (track_idx, track) in tracks.iter().enumerate() {
                for (clip_idx, clip) in track.clips.iter().enumerate() {
                    if clip.pitch_correction_points.is_empty() {
                        continue;
                    }
                    if clip.pitch_correction_mode
                        == maolan_engine::message::PitchCorrectionMode::Resynth
                        && let Some(preview_name) = clip.pitch_correction_preview_name.clone()
                    {
                        let preview_path = if std::path::PathBuf::from(&preview_name).is_absolute()
                        {
                            std::path::PathBuf::from(&preview_name)
                        } else {
                            session_root.join(&preview_name)
                        };
                        if preview_path.exists()
                            && let Ok(preview_frames) =
                                Self::audio_clip_source_length(&preview_path)
                        {
                            direct_previews.push((
                                track_idx,
                                clip_idx,
                                preview_name,
                                preview_frames,
                            ));
                            continue;
                        }
                    }
                    let source_name = clip
                        .pitch_correction_source_name
                        .clone()
                        .unwrap_or_else(|| clip.name.clone());
                    let source_path = if std::path::PathBuf::from(&source_name).is_absolute() {
                        std::path::PathBuf::from(&source_name)
                    } else {
                        session_root.join(&source_name)
                    };
                    let clip_name = clip.name.clone();
                    let offset = clip.pitch_correction_source_offset.unwrap_or(clip.offset);
                    let length = clip.pitch_correction_source_length.unwrap_or(clip.length);
                    let points = clip.pitch_correction_points.clone();
                    let inertia_ms = clip.pitch_correction_inertia_ms.unwrap_or(100);
                    let formant = clip.pitch_correction_formant_compensation.unwrap_or(true);
                    let session_root = session_root.to_path_buf();
                    handles.push(tokio::spawn(async move {
                        let result = Maolan::render_audio_clip_pitch_correction_with_timestretch(
                            &source_path,
                            &session_root,
                            &clip_name,
                            offset,
                            length,
                            &points,
                            inertia_ms,
                            formant,
                            |_, _| {},
                        )
                        .await;
                        (track_idx, clip_idx, result)
                    }));
                }
            }
            if !handles.is_empty() {
                progress_callback(0.02, Some("Rendering pitch correction...".to_string()));
                tokio::task::yield_now().await;
                for handle in handles {
                    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(io::Error::other("Export cancelled".to_string()));
                    }
                    let (track_idx, clip_idx, result) = handle.await.map_err(|e| {
                        io::Error::other(format!("Pitch correction task panicked: {e}"))
                    })?;
                    let (rendered_name, rendered_length, _) = result
                        .map_err(|e| io::Error::other(format!("Pitch correction failed: {e}")))?;
                    tracks[track_idx].clips[clip_idx].name = rendered_name;
                    tracks[track_idx].clips[clip_idx].offset = 0;
                    tracks[track_idx].clips[clip_idx].length = rendered_length.max(1);
                    tracks[track_idx].clips[clip_idx]
                        .pitch_correction_points
                        .clear();
                }
            }
            for (track_idx, clip_idx, preview_name, preview_frames) in direct_previews {
                tracks[track_idx].clips[clip_idx].name = preview_name;
                tracks[track_idx].clips[clip_idx].offset = 0;
                tracks[track_idx].clips[clip_idx].length = preview_frames.max(1);
                tracks[track_idx].clips[clip_idx]
                    .pitch_correction_points
                    .clear();
            }
        }

        if total_length == 0 {
            return Err(io::Error::other(
                "No audio clips found. Nothing to export.".to_string(),
            ));
        }
        let (range_start, range_end) = match options.export_range {
            ExportRange::Session => options.session_range,
            ExportRange::Loop => options.loop_range,
            ExportRange::Punch => options.punch_range,
            ExportRange::All => Some((0, total_length)),
        }
        .ok_or_else(|| {
            io::Error::other(format!(
                "The selected export range ({}) is not available",
                options.export_range
            ))
        })?;
        if range_end <= range_start {
            return Err(io::Error::other("Export range must have a positive length"));
        }
        if export_formats.is_empty() {
            return Err(io::Error::other("Select at least one export format"));
        }

        let stem_mode_label = if matches!(render_mode, ExportRenderMode::StemsPreFader) {
            "pre"
        } else {
            "post"
        };
        let export_parent = export_path.parent().unwrap_or_else(|| Path::new("."));
        let export_stem = export_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("export");
        let stem_dir = export_parent.join(format!("{export_stem}_stems"));

        let mut temp_bounce_files: Vec<PathBuf> = Vec::new();
        // Stems reported done by the engine job; consumed by the stem loop.
        let mut bounced_stems: Vec<OfflineBounceStem> = Vec::new();
        let is_post_fader = matches!(render_mode, ExportRenderMode::StemsPostFader);
        let has_solo = tracks.iter().any(|track| track.soloed);
        let parent_of: HashMap<String, Option<String>> = tracks
            .iter()
            .map(|track| (track.name.clone(), track.parent_track.clone()))
            .collect();
        let soloed_names: HashSet<String> = tracks
            .iter()
            .filter(|track| track.soloed)
            .map(|track| track.name.clone())
            .collect();
        if !matches!(render_mode, ExportRenderMode::Mixdown) {
            // Every selected track is bounced in a single engine pass — the
            // way realtime playback renders all tracks at once — with all
            // conversion (sample rate, bit depth, dither, limiter) applied
            // before samples hit disk. Post-fader keeps faders; pre-fader
            // bypasses them (`apply_fader` below). Folders with a soloed
            // descendant are included too — they sound during playback even
            // when the folder itself is not soloed.
            let tracks_to_bounce: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, track)| {
                    if !selected_tracks.contains(&track.name) || track.muted {
                        return false;
                    }
                    !has_solo
                        || track.soloed
                        || (track.is_folder
                            && Self::folder_has_soloed_descendant(
                                &track.name,
                                &parent_of,
                                &soloed_names,
                            ))
                })
                .map(|(idx, _)| idx)
                .collect();

            if !tracks_to_bounce.is_empty() {
                fs::create_dir_all(&stem_dir).map_err(|e| {
                    io::Error::other(format!(
                        "Failed to create stem directory '{}': {}",
                        stem_dir.display(),
                        e
                    ))
                })?;

                let mut stems: Vec<OfflineBounceStem> = Vec::new();
                for track_idx in &tracks_to_bounce {
                    let track = &tracks[*track_idx];
                    // Render only the export window: the track's content end
                    // (a folder's subtree end) capped at the range end. A
                    // track with no content in the window still gets a
                    // silence stem spanning the range, as before.
                    let content_end = if track.is_folder {
                        Self::folder_content_length(track, &tracks)
                    } else {
                        track
                            .clips
                            .iter()
                            .map(|clip| clip.start.saturating_add(clip.length))
                            .max()
                            .unwrap_or(0)
                    }
                    .min(range_end);
                    let render_length = content_end
                        .saturating_sub(range_start)
                        .max(range_end - range_start)
                        .max(1);
                    let automation_lanes = {
                        let state_guard = state.read().expect("state lock poisoned");
                        if let Some(t) = state_guard.tracks.iter().find(|t| t.name == track.name) {
                            build_offline_automation_lanes(&t.automation_lanes)
                        } else {
                            Vec::new()
                        }
                    };
                    // Normalization needs a separate sweep after the render:
                    // the engine writes one WAV temp at the export rate and
                    // bit depth, which the stem loop below measures, gains
                    // and re-encodes. Without normalization the temps are
                    // already the final files in every selected format.
                    let outputs: Vec<OfflineStemOutput> = if normalize {
                        let temp_path = stem_dir.join(format!(
                            ".maolan_bounce_{}_{}.wav",
                            std::process::id(),
                            Self::sanitize_export_component(&track.name)
                        ));
                        temp_bounce_files.push(temp_path.clone());
                        vec![OfflineStemOutput {
                            path: temp_path.to_string_lossy().to_string(),
                            format: maolan_engine::audio_codec::AudioEncodeFormat::Wav(
                                Self::export_bit_depth_to_wav(bit_depth),
                            ),
                            dither: Self::export_dither_to_engine(dither),
                        }]
                    } else {
                        export_formats
                            .iter()
                            .map(|format| {
                                let temp_path = stem_dir.join(format!(
                                    ".maolan_bounce_{}_{}.{}",
                                    std::process::id(),
                                    Self::sanitize_export_component(&track.name),
                                    Self::export_format_extension(*format)
                                ));
                                temp_bounce_files.push(temp_path.clone());
                                OfflineStemOutput {
                                    path: temp_path.to_string_lossy().to_string(),
                                    format: Self::export_format_to_engine(*format, bit_depth),
                                    dither: Self::export_dither_to_engine(dither),
                                }
                            })
                            .collect()
                    };
                    stems.push(OfflineBounceStem {
                        track_name: track.name.clone(),
                        start_sample: range_start,
                        length_samples: render_length,
                        sample_rate: sample_rate.max(1) as u32,
                        limiter_ceiling: if master_limiter && !normalize {
                            Some(master_limiter_ceiling_dbtp)
                        } else {
                            None
                        },
                        automation_lanes,
                        apply_fader: is_post_fader,
                        outputs,
                    });
                }

                progress_callback(0.05, Some("Bouncing tracks...".to_string()));
                tokio::task::yield_now().await;
                if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    return Err(io::Error::other("Export cancelled".to_string()));
                }
                if let Err(e) = CLIENT
                    .send(EngineMessage::Request(Action::StemsOfflineBounce { stems }))
                    .await
                {
                    return Err(io::Error::other(format!(
                        "Failed to request stems bounce: {e}"
                    )));
                }

                if let Some(notify) = bounce_notify {
                    let finished = loop {
                        notify.notified().await;
                        let outcome = options
                            .stem_bounce_outcome
                            .lock()
                            .expect("stem bounce outcome lock poisoned");
                        match &*outcome {
                            StemBounceOutcome::Pending => continue,
                            StemBounceOutcome::Canceled => {
                                return Err(io::Error::other("Export cancelled".to_string()));
                            }
                            StemBounceOutcome::Failed(e) => {
                                return Err(io::Error::other(format!("Stem render failed: {e}")));
                            }
                            StemBounceOutcome::Done(stems) => break stems.clone(),
                        }
                    };
                    bounced_stems.extend(finished);
                    progress_callback(0.20, Some("Bounces complete".to_string()));
                    tokio::task::yield_now().await;
                }
            }
        }

        if !matches!(render_mode, ExportRenderMode::Mixdown) && selected_tracks.is_empty() {
            return Err(io::Error::other(
                "Stem export requires at least one selected track",
            ));
        }
        progress_callback(0.1, Some("Loading and mixing tracks".to_string()));
        tokio::task::yield_now().await;
        if matches!(render_mode, ExportRenderMode::Mixdown) {
            let output_ports = if selected_hw_out_ports.is_empty() {
                let mut routed_ports: Vec<usize> = connections
                    .iter()
                    .filter(|conn| conn.kind == Kind::Audio && conn.to_track == "hw:out")
                    .map(|conn| conn.to_port)
                    .collect();
                routed_ports.sort_unstable();
                routed_ports.dedup();
                routed_ports
            } else {
                selected_hw_out_ports
            };
            if output_ports.is_empty() {
                return Err(io::Error::other(
                    "Mixdown export requires at least one selected hw:out port",
                ));
            }
            let output_channels = output_ports.len();
            let normalize_params = ExportNormalizeParams {
                mode: normalize_mode,
                target_dbfs: normalize_target_dbfs,
                target_lufs: normalize_target_lufs,
                true_peak_dbtp: normalize_true_peak_dbtp,
                tp_limiter: normalize_tp_limiter,
                sample_rate,
                output_channels,
            };
            let hw_out_channel_map: HashMap<usize, usize> = output_ports
                .iter()
                .enumerate()
                .map(|(channel_idx, port)| (*port, channel_idx))
                .collect();
            let track_map: HashMap<String, ExportTrackData> =
                tracks.iter().map(|t| (t.name.clone(), t.clone())).collect();
            let mut mixed_buffer = vec![0.0_f32; total_length * output_channels];
            for (track_idx, track) in tracks.iter().enumerate() {
                if track.muted || (has_solo && !track.soloed) {
                    continue;
                }
                let track_progress_start = 0.1 + (track_idx as f32 / tracks.len() as f32) * 0.7;
                let track_progress_span = 0.7 / tracks.len() as f32;
                progress_callback(
                    track_progress_start,
                    Some(format!("Processing track: {}", track.name)),
                );
                tokio::task::yield_now().await;
                let mut routed_ports: Vec<(usize, usize)> = Vec::new();
                for source_port in 0..track.output_ports {
                    let mut visited = HashSet::new();
                    for hw_out_port in Self::reachable_hw_out_ports(
                        &track.name,
                        source_port,
                        &connections,
                        &track_map,
                        &mut visited,
                    ) {
                        if let Some(&dest_channel) = hw_out_channel_map.get(&hw_out_port) {
                            routed_ports.push((source_port, dest_channel));
                        }
                    }
                }
                routed_ports.sort_unstable();
                routed_ports.dedup();
                if routed_ports.is_empty() {
                    continue;
                }
                let track_buffer = Self::mix_track_clips_to_channels(
                    &track.clips,
                    session_root,
                    total_length,
                    track.output_ports,
                    track.level,
                    track.balance,
                    true,
                )?;
                let valid_ports: Vec<(usize, usize)> = routed_ports
                    .into_iter()
                    .filter(|(s, _)| *s < track.output_ports)
                    .collect();
                let is_identity = output_channels == track.output_ports
                    && valid_ports.len() == output_channels
                    && valid_ports.iter().all(|(s, d)| s == d)
                    && valid_ports.iter().map(|(s, _)| *s).max()
                        == Some(output_channels.saturating_sub(1));
                if is_identity {
                    maolan_engine::simd::add_inplace(&mut mixed_buffer, &track_buffer);
                } else if valid_ports.len() == 1 {
                    let (source_port, dest_channel) = valid_ports[0];
                    let mut mixed_idx = dest_channel;
                    let mut track_idx = source_port;
                    for _ in 0..total_length {
                        mixed_buffer[mixed_idx] += track_buffer[track_idx];
                        mixed_idx += output_channels;
                        track_idx += track.output_ports;
                    }
                } else {
                    let is_stereo_swap = output_channels == 2
                        && track.output_ports == 2
                        && valid_ports.len() == 2
                        && valid_ports[0] == (0, 1)
                        && valid_ports[1] == (1, 0);
                    if is_stereo_swap {
                        // Hand-rolled SSE rather than `fearless_simd`: the
                        // adjacent-pair lane shuffle (`0xB1`) has no portable
                        // equivalent in fearless_simd 1.x, and expressing it
                        // through deinterleave/interleave would need scratch
                        // buffers in this accumulation hot path.
                        #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
                        unsafe {
                            #[cfg(target_arch = "x86")]
                            use std::arch::x86::*;
                            #[cfg(target_arch = "x86_64")]
                            use std::arch::x86_64::*;
                            let mut frame = 0;
                            let end = total_length.saturating_sub(3);
                            while frame < end {
                                let t1 = _mm_loadu_ps(track_buffer.as_ptr().add(frame * 2));
                                let t2 = _mm_loadu_ps(track_buffer.as_ptr().add(frame * 2 + 4));
                                let shuffled1 = _mm_shuffle_ps(t1, t1, 0xB1);
                                let shuffled2 = _mm_shuffle_ps(t2, t2, 0xB1);
                                let m1 = _mm_loadu_ps(mixed_buffer.as_ptr().add(frame * 2));
                                let m2 = _mm_loadu_ps(mixed_buffer.as_ptr().add(frame * 2 + 4));
                                _mm_storeu_ps(
                                    mixed_buffer.as_mut_ptr().add(frame * 2),
                                    _mm_add_ps(m1, shuffled1),
                                );
                                _mm_storeu_ps(
                                    mixed_buffer.as_mut_ptr().add(frame * 2 + 4),
                                    _mm_add_ps(m2, shuffled2),
                                );
                                frame += 4;
                            }
                            for frame in frame..total_length {
                                let track_base = frame * 2;
                                let mixed_base = frame * 2;
                                mixed_buffer[mixed_base + 1] += track_buffer[track_base];
                                mixed_buffer[mixed_base] += track_buffer[track_base + 1];
                            }
                        }
                        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86")))]
                        {
                            for frame in 0..total_length {
                                let track_base = frame * 2;
                                let mixed_base = frame * 2;
                                mixed_buffer[mixed_base + 1] += track_buffer[track_base];
                                mixed_buffer[mixed_base] += track_buffer[track_base + 1];
                            }
                        }
                    } else {
                        for (source_port, dest_channel) in &valid_ports {
                            let mut mixed_idx = *dest_channel;
                            let mut track_idx = *source_port;
                            for _ in 0..total_length {
                                mixed_buffer[mixed_idx] += track_buffer[track_idx];
                                mixed_idx += output_channels;
                                track_idx += track.output_ports;
                            }
                        }
                    }
                }
                progress_callback(
                    track_progress_start + track_progress_span,
                    Some(format!("Finished: {}", track.name)),
                );
                tokio::task::yield_now().await;
            }
            mixed_buffer =
                Self::crop_export_range(&mixed_buffer, range_start, range_end, output_channels);
            if realtime_fallback {
                progress_callback(0.82, Some("Real-time fallback pacing".to_string()));
                let seconds = (total_length as f64 / sample_rate.max(1) as f64).max(0.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
            }

            if normalize {
                Self::apply_export_normalization(&mut mixed_buffer, normalize_params)?;
            }
            if master_limiter {
                let ceiling_amp = 10.0_f32
                    .powf(master_limiter_ceiling_dbtp / 20.0)
                    .clamp(0.0, 1.0);
                maolan_engine::simd::clamp_inplace(&mut mixed_buffer, -ceiling_amp, ceiling_amp);
            }
            let base_path = Self::export_base_path(export_path.to_path_buf());
            let write_span = 0.1 / export_formats.len().max(1) as f32;
            for (format_idx, format) in export_formats.iter().enumerate() {
                let write_progress = 0.9 + write_span * format_idx as f32;
                progress_callback(
                    write_progress.clamp(0.0, 0.99),
                    Some(format!("Writing {} ({bit_depth})", format)),
                );
                tokio::task::yield_now().await;
                let out_path = base_path.with_extension(Self::export_format_extension(*format));
                Self::write_export_audio(ExportWriteRequest {
                    export_path: &out_path,
                    mixed_buffer: &mixed_buffer,
                    sample_rate,
                    output_channels,
                    bit_depth,
                    dither,
                    format: *format,
                })?;
            }
            progress_callback(1.0, Some("Complete".to_string()));

            for path in &temp_bounce_files {
                let _ = fs::remove_file(path);
            }
            return Ok(());
        }

        // A folder with a soloed descendant sounds during playback (the
        // engine's mute/solo policy enables it), so it gets a stem even
        // though the folder itself is not soloed.
        let selected_tracks: Vec<_> = tracks
            .iter()
            .filter(|track| {
                if !selected_tracks.contains(&track.name) || track.muted {
                    return false;
                }
                !has_solo
                    || track.soloed
                    || (track.is_folder
                        && Self::folder_has_soloed_descendant(
                            &track.name,
                            &parent_of,
                            &soloed_names,
                        ))
            })
            .collect();
        if selected_tracks.is_empty() {
            return Err(io::Error::other(
                "No selected tracks are eligible for stem export",
            ));
        }

        for (idx, track) in selected_tracks.iter().enumerate() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(io::Error::other("Export cancelled".to_string()));
            }
            let start = 0.1 + (idx as f32 / selected_tracks.len() as f32) * 0.75;
            progress_callback(start, Some(format!("Rendering stem: {}", track.name)));
            tokio::task::yield_now().await;
            let Some(stem) = bounced_stems
                .iter()
                .find(|stem| stem.track_name == track.name)
            else {
                continue;
            };
            if normalize {
                // Separate sweep: measure and gain the rendered WAV temp
                // (already at the export sample rate and bit depth), apply
                // the master limiter, and encode the final format(s).
                let temp_path = PathBuf::from(&stem.outputs[0].path);
                let (mut samples, channels, decoded_rate) =
                    decode_audio_to_f32_interleaved_sync(&temp_path).map_err(|e| {
                        io::Error::other(format!(
                            "Failed to decode bounced audio '{}': {}",
                            temp_path.display(),
                            e
                        ))
                    })?;
                Self::apply_export_normalization(
                    &mut samples,
                    ExportNormalizeParams {
                        mode: normalize_mode,
                        target_dbfs: normalize_target_dbfs,
                        target_lufs: normalize_target_lufs,
                        true_peak_dbtp: normalize_true_peak_dbtp,
                        tp_limiter: normalize_tp_limiter,
                        sample_rate: decoded_rate as i32,
                        output_channels: channels,
                    },
                )?;
                if master_limiter {
                    let ceiling_amp = 10.0_f32
                        .powf(master_limiter_ceiling_dbtp / 20.0)
                        .clamp(0.0, 1.0);
                    maolan_engine::simd::clamp_inplace(&mut samples, -ceiling_amp, ceiling_amp);
                }
                for format in &export_formats {
                    let stem_file = stem_dir.join(format!(
                        "{}_{}.{}",
                        Self::sanitize_export_component(&track.name),
                        stem_mode_label,
                        Self::export_format_extension(*format)
                    ));
                    Self::write_export_audio(ExportWriteRequest {
                        export_path: &stem_file,
                        mixed_buffer: &samples,
                        sample_rate: decoded_rate as i32,
                        output_channels: channels,
                        bit_depth,
                        dither,
                        format: *format,
                    })?;
                }
            } else {
                // The engine already converted everything during the render:
                // rename each temp into its final stem name as-is.
                for output in &stem.outputs {
                    let stem_file = stem_dir.join(format!(
                        "{}_{}.{}",
                        Self::sanitize_export_component(&track.name),
                        stem_mode_label,
                        Self::engine_format_extension(output.format)
                    ));
                    fs::rename(&output.path, &stem_file)?;
                }
            }
            if realtime_fallback {
                let seconds = (total_length as f64 / sample_rate.max(1) as f64).max(0.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
            }
        }
        progress_callback(
            1.0,
            Some(format!(
                "Complete (stems written to {})",
                stem_dir.display()
            )),
        );

        for path in &temp_bounce_files {
            let _ = fs::remove_file(path);
        }
        Ok(())
    }

    fn midi_length_in_samples(path: &Path, sample_rate: f64) -> std::io::Result<usize> {
        let bytes = fs::read(path)?;
        let smf = Smf::parse(&bytes).map_err(|e| {
            io::Error::other(format!("Failed to parse MIDI '{}': {e}", path.display()))
        })?;
        let Timing::Metrical(ppq) = smf.header.timing else {
            return Ok(sample_rate.max(1.0) as usize);
        };
        let ppq = u64::from(ppq.as_int().max(1));
        let mut tempo_changes: Vec<(u64, u32)> = vec![(0, 500_000)];
        let mut max_tick = 0_u64;
        for track in &smf.tracks {
            let mut tick = 0_u64;
            for event in track {
                tick = tick.saturating_add(event.delta.as_int() as u64);
                max_tick = max_tick.max(tick);
                if let TrackEventKind::Meta(MetaMessage::Tempo(us_per_q)) = event.kind {
                    tempo_changes.push((tick, us_per_q.as_int()));
                }
            }
        }
        tempo_changes.sort_by_key(|(tick, _)| *tick);
        let mut normalized_tempos: Vec<(u64, u32)> = Vec::with_capacity(tempo_changes.len());
        for (tick, tempo) in tempo_changes {
            if let Some(last) = normalized_tempos.last_mut()
                && last.0 == tick
            {
                last.1 = tempo;
            } else {
                normalized_tempos.push((tick, tempo));
            }
        }
        let ticks_to_samples = |tick: u64| -> usize {
            let mut total_us: u128 = 0;
            let mut prev_tick = 0_u64;
            let mut current_tempo_us = 500_000_u32;
            for (change_tick, tempo_us) in &normalized_tempos {
                if *change_tick > tick {
                    break;
                }
                let span = change_tick.saturating_sub(prev_tick);
                total_us = total_us.saturating_add(
                    u128::from(span).saturating_mul(u128::from(current_tempo_us)) / u128::from(ppq),
                );
                prev_tick = *change_tick;
                current_tempo_us = *tempo_us;
            }
            let rem = tick.saturating_sub(prev_tick);
            total_us = total_us.saturating_add(
                u128::from(rem).saturating_mul(u128::from(current_tempo_us)) / u128::from(ppq),
            );
            ((total_us as f64 / 1_000_000.0) * sample_rate).round() as usize
        };
        Ok(ticks_to_samples(max_tick).max(1))
    }

    fn midi_ticks_to_samples(smf: &Smf<'_>, sample_rate: f64) -> Option<MidiTickMap> {
        let Timing::Metrical(ppq) = smf.header.timing else {
            return None;
        };
        let ppq = u64::from(ppq.as_int().max(1));
        let mut tempo_changes: Vec<(u64, u32)> = vec![(0, 500_000)];
        let mut max_tick = 0_u64;
        for track in &smf.tracks {
            let mut tick = 0_u64;
            for event in track {
                tick = tick.saturating_add(event.delta.as_int() as u64);
                max_tick = max_tick.max(tick);
                if let TrackEventKind::Meta(MetaMessage::Tempo(us_per_q)) = event.kind {
                    tempo_changes.push((tick, us_per_q.as_int()));
                }
            }
        }
        tempo_changes.sort_by_key(|(tick, _)| *tick);
        let mut normalized_tempos: Vec<(u64, u32)> = Vec::with_capacity(tempo_changes.len());
        for (tick, tempo) in tempo_changes {
            if let Some(last) = normalized_tempos.last_mut()
                && last.0 == tick
            {
                last.1 = tempo;
            } else {
                normalized_tempos.push((tick, tempo));
            }
        }
        let normalized_tempos = Arc::new(normalized_tempos);
        let mapper = {
            let normalized_tempos = normalized_tempos.clone();
            move |tick: u64| -> usize {
                let mut total_us: u128 = 0;
                let mut prev_tick = 0_u64;
                let mut current_tempo_us = 500_000_u32;
                for (change_tick, tempo_us) in normalized_tempos.iter() {
                    if *change_tick > tick {
                        break;
                    }
                    let span = change_tick.saturating_sub(prev_tick);
                    total_us = total_us.saturating_add(
                        u128::from(span).saturating_mul(u128::from(current_tempo_us))
                            / u128::from(ppq),
                    );
                    prev_tick = *change_tick;
                    current_tempo_us = *tempo_us;
                }
                let rem = tick.saturating_sub(prev_tick);
                total_us = total_us.saturating_add(
                    u128::from(rem).saturating_mul(u128::from(current_tempo_us)) / u128::from(ppq),
                );
                ((total_us as f64 / 1_000_000.0) * sample_rate).round() as usize
            }
        };
        Some((Box::new(mapper), ppq, max_tick))
    }

    fn parse_midi_clip_for_piano(
        path: &Path,
        sample_rate: f64,
        clip_start: usize,
    ) -> std::io::Result<PianoParseResult> {
        let bytes = fs::read(path)?;
        let smf = Smf::parse(&bytes).map_err(|e| {
            io::Error::other(format!("Failed to parse MIDI '{}': {e}", path.display()))
        })?;
        let Some((ticks_to_samples, ppq, max_tick)) =
            Self::midi_ticks_to_samples(&smf, sample_rate)
        else {
            return Ok((vec![], vec![], vec![], sample_rate.max(1.0) as usize));
        };

        let mut notes = Vec::<PianoNote>::new();
        let mut controllers = Vec::<PianoControllerPoint>::new();
        let mut sysexes = Vec::<PianoSysExPoint>::new();
        let mut active_notes: HashMap<(u8, u8), Vec<(u64, u8)>> = HashMap::new();

        for track in &smf.tracks {
            let mut tick = 0_u64;
            for event in track {
                tick = tick.saturating_add(event.delta.as_int() as u64);
                match event.kind {
                    TrackEventKind::Midi { channel, message } => {
                        let channel = channel.as_int();
                        match message {
                            midly::MidiMessage::NoteOn { key, vel } => {
                                let pitch = key.as_int();
                                let velocity = vel.as_int();
                                if velocity == 0 {
                                    if let Some(starts) = active_notes.get_mut(&(channel, pitch))
                                        && let Some((start_tick, start_vel)) = starts.pop()
                                    {
                                        let start_sample = ticks_to_samples(start_tick);
                                        let end_sample = ticks_to_samples(tick);
                                        let length_samples =
                                            end_sample.saturating_sub(start_sample).max(1);
                                        notes.push(PianoNote {
                                            start_sample,
                                            length_samples,
                                            pitch,
                                            velocity: start_vel,
                                            channel,
                                            mpe: Default::default(),
                                        });
                                    }
                                } else {
                                    active_notes
                                        .entry((channel, pitch))
                                        .or_default()
                                        .push((tick, velocity));
                                }
                            }
                            midly::MidiMessage::NoteOff { key, .. } => {
                                let pitch = key.as_int();
                                if let Some(starts) = active_notes.get_mut(&(channel, pitch))
                                    && let Some((start_tick, start_vel)) = starts.pop()
                                {
                                    let start_sample = ticks_to_samples(start_tick);
                                    let end_sample = ticks_to_samples(tick);
                                    let length_samples =
                                        end_sample.saturating_sub(start_sample).max(1);
                                    notes.push(PianoNote {
                                        start_sample,
                                        length_samples,
                                        pitch,
                                        velocity: start_vel,
                                        channel,
                                        mpe: Default::default(),
                                    });
                                }
                            }
                            midly::MidiMessage::Controller { controller, value } => {
                                controllers.push(PianoControllerPoint {
                                    sample: ticks_to_samples(tick),
                                    controller: controller.as_int(),
                                    value: value.as_int(),
                                    channel,
                                });
                            }
                            _ => {}
                        }
                    }
                    TrackEventKind::SysEx(payload) => {
                        let mut data = Vec::with_capacity(payload.len() + 2);
                        data.push(0xF0);
                        data.extend_from_slice(payload);
                        if data.last().copied() != Some(0xF7) {
                            data.push(0xF7);
                        }
                        sysexes.push(PianoSysExPoint {
                            sample: ticks_to_samples(tick),
                            data,
                        });
                    }
                    TrackEventKind::Escape(payload) => {
                        let mut data = Vec::with_capacity(payload.len() + 1);
                        data.push(0xF7);
                        data.extend_from_slice(payload);
                        sysexes.push(PianoSysExPoint {
                            sample: ticks_to_samples(tick),
                            data,
                        });
                    }
                    _ => {}
                }
            }
        }

        for ((channel, pitch), starts) in active_notes {
            for (start_tick, velocity) in starts {
                let start_sample = ticks_to_samples(start_tick);
                let end_sample = ticks_to_samples(start_tick.saturating_add(ppq / 8));
                let length_samples = end_sample.saturating_sub(start_sample).max(1);
                notes.push(PianoNote {
                    start_sample,
                    length_samples,
                    pitch,
                    velocity,
                    channel,
                    mpe: Default::default(),
                });
            }
        }

        notes.sort_by_key(|n| (n.start_sample, n.pitch));
        controllers.sort_by_key(|c| (c.sample, c.controller));
        sysexes.sort_by_key(|s| s.sample);
        let mut clip_len = notes
            .iter()
            .map(|n| n.start_sample.saturating_add(n.length_samples))
            .chain(controllers.iter().map(|c| c.sample))
            .chain(sysexes.iter().map(|s| s.sample))
            .max()
            .unwrap_or_else(|| ticks_to_samples(max_tick))
            .max(1);

        let min_sample = notes
            .iter()
            .map(|n| n.start_sample)
            .chain(controllers.iter().map(|c| c.sample))
            .chain(sysexes.iter().map(|s| s.sample))
            .min()
            .unwrap_or(0);
        if min_sample >= clip_start && clip_start > 0 {
            for note in &mut notes {
                note.start_sample = note.start_sample.saturating_sub(clip_start);
            }
            for ctrl in &mut controllers {
                ctrl.sample = ctrl.sample.saturating_sub(clip_start);
            }
            for sysex in &mut sysexes {
                sysex.sample = sysex.sample.saturating_sub(clip_start);
            }
            clip_len = clip_len.saturating_sub(clip_start).max(1);
        }

        Ok((notes, controllers, sysexes, clip_len))
    }

    fn import_midi_to_session(
        src_path: &Path,
        session_root: &Path,
        sample_rate: f64,
    ) -> std::io::Result<(String, usize)> {
        let stem = src_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("midi");
        let ext = Self::file_extension_lower(src_path).unwrap_or_else(|| "mid".to_string());
        let rel = Self::unique_import_rel_path(session_root, "midi", stem, &ext)?;
        let dst = session_root.join(&rel);
        fs::create_dir_all(session_root.join("midi"))?;
        fs::copy(src_path, &dst).map_err(|e| {
            io::Error::other(format!(
                "Failed to copy MIDI '{}' to '{}': {e}",
                src_path.display(),
                dst.display()
            ))
        })?;
        let length = Self::midi_length_in_samples(&dst, sample_rate)?;
        Ok((rel, length.max(1)))
    }

    fn plugin_node_to_json(
        node: &maolan_engine::message::PluginGraphNode,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        use maolan_engine::message::PluginGraphNode;
        match node {
            PluginGraphNode::TrackInput => Some(json!({"type":"track_input"})),
            PluginGraphNode::TrackOutput => Some(json!({"type":"track_output"})),
            #[cfg(unix)]
            PluginGraphNode::Lv2PluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"plugin","plugin_index":idx})),
            PluginGraphNode::Vst3PluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"vst3_plugin","plugin_index":idx})),
            #[cfg(target_os = "macos")]
            PluginGraphNode::AuPluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"au_plugin","plugin_index":idx})),
            PluginGraphNode::ClapPluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"clap_plugin","plugin_index":idx})),
        }
    }

    #[allow(dead_code)]
    fn plugin_node_from_json_with_runtime_nodes(
        v: &Value,
        runtime_nodes: &[maolan_engine::message::PluginGraphNode],
    ) -> Option<maolan_engine::message::PluginGraphNode> {
        use maolan_engine::message::PluginGraphNode;
        if let Some(node_name) = v.as_str() {
            return match node_name {
                "TrackInput" => Some(PluginGraphNode::TrackInput),
                "TrackOutput" => Some(PluginGraphNode::TrackOutput),
                _ => None,
            };
        }

        let t = v["type"].as_str()?;
        match t {
            "track_input" => Some(PluginGraphNode::TrackInput),
            "track_output" => Some(PluginGraphNode::TrackOutput),
            #[cfg(unix)]
            "plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::Lv2PluginInstance(_)).then(|| node.clone())
                }),
            #[cfg(not(unix))]
            "plugin" => None,
            "vst3_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::Vst3PluginInstance(_)).then(|| node.clone())
                }),
            #[cfg(target_os = "macos")]
            "au_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::AuPluginInstance(_)).then(|| node.clone())
                }),
            "clap_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::ClapPluginInstance(_)).then(|| node.clone())
                }),
            _ => None,
        }
    }

    fn connectable_ref_to_json(
        ref_: &ConnectableRef,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        match ref_ {
            ConnectableRef::TrackInput => Some(json!({"type": "track_input"})),
            ConnectableRef::TrackOutput => Some(json!({"type": "track_output"})),
            ConnectableRef::ChildTrack(name) => Some(json!({"type": "child_track", "name": name})),
            ConnectableRef::ClapPlugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "clap_plugin",
                    "plugin_index": idx,
                })
            }),
            ConnectableRef::Vst3Plugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "vst3_plugin",
                    "plugin_index": idx,
                })
            }),
            #[cfg(target_os = "macos")]
            ConnectableRef::AuPlugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "au_plugin",
                    "plugin_index": idx,
                })
            }),
            #[cfg(unix)]
            ConnectableRef::Lv2Plugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "lv2_plugin",
                    "plugin_index": idx,
                })
            }),
        }
    }

    fn connectable_ref_from_json(
        v: &Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> Option<ConnectableRef> {
        let t = v["type"].as_str()?;
        match t {
            "track_input" => Some(ConnectableRef::TrackInput),
            "track_output" => Some(ConnectableRef::TrackOutput),
            "child_track" => Some(ConnectableRef::ChildTrack(v["name"].as_str()?.to_string())),
            "clap_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::ClapPlugin)
            }
            "vst3_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::Vst3Plugin)
            }
            #[cfg(target_os = "macos")]
            "au_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id.get(&idx).copied().map(ConnectableRef::AuPlugin)
            }
            #[cfg(unix)]
            "lv2_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::Lv2Plugin)
            }
            _ => None,
        }
    }

    fn connectable_connection_to_json(
        conn: &ConnectableConnection,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        let from = Self::connectable_ref_to_json(&conn.from, id_to_index)?;
        let to = Self::connectable_ref_to_json(&conn.to, id_to_index)?;
        Some(json!({
            "from": from,
            "from_port": conn.from_port,
            "to": to,
            "to_port": conn.to_port,
            "kind": Self::kind_to_json(conn.kind),
        }))
    }

    fn connectable_connections_from_json(
        arr: &serde_json::Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> Vec<ConnectableConnection> {
        arr.as_array()
            .map(|connections| {
                connections
                    .iter()
                    .filter_map(|c| {
                        let from = Self::connectable_ref_from_json(&c["from"], index_to_id)?;
                        let to = Self::connectable_ref_from_json(&c["to"], index_to_id)?;
                        let kind = Self::kind_from_json(&c["kind"])?;
                        let from_port = c["from_port"].as_u64()? as usize;
                        let to_port = c["to_port"].as_u64()? as usize;
                        Some(ConnectableConnection {
                            from,
                            from_port,
                            to,
                            to_port,
                            kind,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn is_user_connectable_connection(conn: &ConnectableConnection) -> bool {
        let involves_child = matches!(conn.from, ConnectableRef::ChildTrack(_))
            || matches!(conn.to, ConnectableRef::ChildTrack(_));
        let involves_plugin = {
            let plugin = matches!(
                conn.from,
                ConnectableRef::ClapPlugin(_) | ConnectableRef::Vst3Plugin(_)
            ) || matches!(
                conn.to,
                ConnectableRef::ClapPlugin(_) | ConnectableRef::Vst3Plugin(_)
            );
            #[cfg(target_os = "macos")]
            let plugin = plugin
                || matches!(conn.from, ConnectableRef::AuPlugin(_))
                || matches!(conn.to, ConnectableRef::AuPlugin(_));
            #[cfg(unix)]
            {
                plugin
                    || matches!(conn.from, ConnectableRef::Lv2Plugin(_))
                    || matches!(conn.to, ConnectableRef::Lv2Plugin(_))
            }
            #[cfg(not(unix))]
            {
                plugin
            }
        };
        involves_child || involves_plugin
    }

    fn plugin_graph_snapshot_to_json(
        previous_graph: Option<&Value>,
        plugins: &[maolan_engine::message::PluginGraphPlugin],
        connections: &[maolan_engine::message::PluginGraphConnection],
    ) -> Value {
        let id_to_index: std::collections::HashMap<usize, usize> = plugins
            .iter()
            .enumerate()
            .map(|(idx, plugin)| (plugin.instance_id, idx))
            .collect();
        let previous_plugin_states = previous_graph
            .and_then(|graph| graph.get("plugins"))
            .and_then(Value::as_array)
            .map(|plugins| {
                plugins
                    .iter()
                    .filter_map(|plugin| {
                        Some((
                            (
                                plugin.get("format")?.as_str()?.to_string(),
                                plugin.get("uri")?.as_str()?.to_string(),
                            ),
                            plugin.get("state").cloned().unwrap_or(Value::Null),
                        ))
                    })
                    .collect::<std::collections::HashMap<(String, String), Value>>()
            })
            .unwrap_or_default();
        let plugins_json = plugins
            .iter()
            .map(|plugin| {
                let state_json = plugin.state.clone().unwrap_or_else(|| {
                    previous_plugin_states
                        .get(&(plugin.format.clone(), plugin.uri.clone()))
                        .cloned()
                        .unwrap_or(Value::Null)
                });
                json!({
                    "format": plugin.format,
                    "uri": plugin.uri,
                    "state": state_json,
                    "bypassed": plugin.bypassed,
                })
            })
            .collect::<Vec<_>>();
        let connections_json = connections
            .iter()
            .filter_map(|connection| {
                let from_node = Self::plugin_node_to_json(&connection.from_node, &id_to_index)?;
                let to_node = Self::plugin_node_to_json(&connection.to_node, &id_to_index)?;
                Some(json!({
                    "from_node": from_node,
                    "from_port": connection.from_port,
                    "to_node": to_node,
                    "to_port": connection.to_port,
                    "kind": Self::kind_to_json(connection.kind),
                }))
            })
            .collect::<Vec<_>>();
        json!({
            "plugins": plugins_json,
            "connections": connections_json,
        })
    }

    #[cfg(all(test, unix))]
    fn plugin_graph_saved_state_from_json<T: serde::de::DeserializeOwned>(
        graph: Option<&Value>,
        plugin_index: usize,
    ) -> Option<T> {
        let state = graph
            .and_then(|graph| graph.get("plugins"))
            .and_then(Value::as_array)
            .and_then(|plugins| plugins.get(plugin_index))
            .and_then(|plugin| plugin.get("state"))
            .cloned()?;
        serde_json::from_value(state).ok()
    }

    #[cfg(unix)]
    fn plugin_graph_json_with_saved_plugin_state(
        graph: Option<&Value>,
        plugin_index: usize,
        state: Value,
    ) -> Option<Value> {
        let mut graph = graph?.clone();
        let plugins = graph.get_mut("plugins")?.as_array_mut()?;
        let plugin = plugins.get_mut(plugin_index)?;
        let plugin_object = plugin.as_object_mut()?;
        plugin_object.insert("state".to_string(), state);
        Some(graph)
    }
    #[cfg(not(unix))]
    fn plugin_graph_json_with_saved_plugin_state(
        _graph: Option<&Value>,
        _plugin_index: usize,
        _state: Value,
    ) -> Option<Value> {
        None
    }

    #[cfg(unix)]
    #[allow(dead_code)]
    fn plugin_graph_plugin_from_saved_json(
        instance_id: usize,
        plugin: &Value,
        lv2_plugins: &[maolan_engine::lv2::Lv2PluginInfo],
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
        #[cfg(target_os = "macos")] au_plugins: &[maolan_engine::au::AuPluginInfo],
        #[cfg(not(target_os = "macos"))] _au_plugins: &[()],
    ) -> Option<maolan_engine::message::PluginGraphPlugin> {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        let uri = plugin.get("uri").and_then(Value::as_str)?.to_string();
        match plugin.get("format").and_then(Value::as_str) {
            Some(format) if format.eq_ignore_ascii_case("LV2") => {
                let info = lv2_plugins.iter().find(|info| info.uri == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Lv2PluginInstance(instance_id),
                    instance_id,
                    format: "LV2".to_string(),
                    uri: uri.clone(),
                    plugin_id: uri.clone(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info.map(|info| info.midi_inputs).unwrap_or(0),
                    midi_outputs: info.map(|info| info.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("VST3") => {
                let info = vst3_plugins.iter().find(|info| info.path == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Vst3PluginInstance(instance_id),
                    instance_id,
                    format: "VST3".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info
                        .map(|info| usize::from(info.has_midi_input))
                        .unwrap_or(0),
                    midi_outputs: info
                        .map(|info| usize::from(info.has_midi_output))
                        .unwrap_or(0),
                    state: None,
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("CLAP") => {
                let info = clap_plugins
                    .iter()
                    .find(|info| info.path == uri)
                    .or_else(|| {
                        clap_plugins.iter().find(|info| {
                            info.path.split_once("::").is_some_and(|(_, id)| id == uri)
                        })
                    });
                let resolved_uri = info
                    .map(|info| info.path.clone())
                    .unwrap_or_else(|| uri.clone());
                let caps = info.and_then(|info| info.capabilities.as_ref());
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::ClapPluginInstance(instance_id),
                    instance_id,
                    format: "CLAP".to_string(),
                    uri: resolved_uri.clone(),
                    plugin_id: resolved_uri
                        .split_once("::")
                        .map(|(_, id)| id.to_string())
                        .unwrap_or_else(|| uri.clone()),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    main_audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    midi_inputs: caps.map(|caps| caps.midi_inputs).unwrap_or(0),
                    midi_outputs: caps.map(|caps| caps.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            #[cfg(target_os = "macos")]
            Some(format) if format.eq_ignore_ascii_case("AU") => {
                let info = au_plugins.iter().find(|info| info.id == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::AuPluginInstance(instance_id),
                    instance_id,
                    format: "AU".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: 0,
                    midi_outputs: 0,
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            _ => None,
        }
    }

    #[cfg(not(unix))]
    #[allow(dead_code)]
    fn plugin_graph_plugin_from_saved_json(
        instance_id: usize,
        plugin: &Value,
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
    ) -> Option<maolan_engine::message::PluginGraphPlugin> {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        let uri = plugin.get("uri").and_then(Value::as_str)?.to_string();
        match plugin.get("format").and_then(Value::as_str) {
            Some(format) if format.eq_ignore_ascii_case("LV2") => None,
            Some(format) if format.eq_ignore_ascii_case("VST3") => {
                let info = vst3_plugins.iter().find(|info| info.path == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Vst3PluginInstance(instance_id),
                    instance_id,
                    format: "VST3".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info
                        .map(|info| usize::from(info.has_midi_input))
                        .unwrap_or(0),
                    midi_outputs: info
                        .map(|info| usize::from(info.has_midi_output))
                        .unwrap_or(0),
                    state: None,
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("CLAP") => {
                let info = clap_plugins
                    .iter()
                    .find(|info| info.path == uri)
                    .or_else(|| {
                        clap_plugins.iter().find(|info| {
                            info.path.split_once("::").is_some_and(|(_, id)| id == uri)
                        })
                    });
                let resolved_uri = info
                    .map(|info| info.path.clone())
                    .unwrap_or_else(|| uri.clone());
                let caps = info.and_then(|info| info.capabilities.as_ref());
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::ClapPluginInstance(instance_id),
                    instance_id,
                    format: "CLAP".to_string(),
                    uri: resolved_uri.clone(),
                    plugin_id: resolved_uri
                        .split_once("::")
                        .map(|(_, id)| id.to_string())
                        .unwrap_or_else(|| uri.clone()),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    main_audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    midi_inputs: caps.map(|caps| caps.midi_inputs).unwrap_or(0),
                    midi_outputs: caps.map(|caps| caps.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            _ => None,
        }
    }

    #[cfg(unix)]
    #[allow(dead_code)]
    fn plugin_graph_snapshot_from_json(
        graph: Option<&Value>,
        lv2_plugins: &[maolan_engine::lv2::Lv2PluginInfo],
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
        #[cfg(target_os = "macos")] au_plugins: &[maolan_engine::au::AuPluginInfo],
        #[cfg(not(target_os = "macos"))] _au_plugins: &[()],
    ) -> maolan_engine::message::PluginGraphSnapshot {
        #[cfg(not(target_os = "macos"))]
        let au_plugins = _au_plugins;
        let Some(graph) = graph else {
            return (Vec::new(), Vec::new());
        };
        let mut plugins = Vec::new();
        let mut runtime_nodes = Vec::new();
        if let Some(plugin_values) = graph.get("plugins").and_then(Value::as_array) {
            for (idx, plugin) in plugin_values.iter().enumerate() {
                let Some(saved) = Self::plugin_graph_plugin_from_saved_json(
                    idx,
                    plugin,
                    lv2_plugins,
                    vst3_plugins,
                    clap_plugins,
                    au_plugins,
                ) else {
                    continue;
                };
                runtime_nodes.push(saved.node.clone());
                plugins.push(saved);
            }
        }

        let mut connections = Vec::new();
        if let Some(connection_values) = graph.get("connections").and_then(Value::as_array) {
            for connection in connection_values {
                let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["from_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["to_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(kind) = Self::kind_from_json(&connection["kind"]) else {
                    continue;
                };
                connections.push(maolan_engine::message::PluginGraphConnection {
                    from_node,
                    from_port: connection["from_port"].as_u64().unwrap_or(0) as usize,
                    to_node,
                    to_port: connection["to_port"].as_u64().unwrap_or(0) as usize,
                    kind,
                });
            }
        }

        (plugins, connections)
    }

    #[cfg(not(unix))]
    #[allow(dead_code)]
    fn plugin_graph_snapshot_from_json(
        graph: Option<&Value>,
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
    ) -> maolan_engine::message::PluginGraphSnapshot {
        let Some(graph) = graph else {
            return (Vec::new(), Vec::new());
        };
        let mut plugins = Vec::new();
        let mut runtime_nodes = Vec::new();
        if let Some(plugin_values) = graph.get("plugins").and_then(Value::as_array) {
            for (idx, plugin) in plugin_values.iter().enumerate() {
                let Some(saved) = Self::plugin_graph_plugin_from_saved_json(
                    idx,
                    plugin,
                    vst3_plugins,
                    clap_plugins,
                ) else {
                    continue;
                };
                runtime_nodes.push(saved.node.clone());
                plugins.push(saved);
            }
        }

        let mut connections = Vec::new();
        if let Some(connection_values) = graph.get("connections").and_then(Value::as_array) {
            for connection in connection_values {
                let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["from_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["to_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(kind) = Self::kind_from_json(&connection["kind"]) else {
                    continue;
                };
                connections.push(maolan_engine::message::PluginGraphConnection {
                    from_node,
                    from_port: connection["from_port"].as_u64().unwrap_or(0) as usize,
                    to_node,
                    to_port: connection["to_port"].as_u64().unwrap_or(0) as usize,
                    kind,
                });
            }
        }

        (plugins, connections)
    }

    fn kind_to_json(kind: Kind) -> Value {
        match kind {
            Kind::Audio => json!("audio"),
            Kind::MIDI => json!("midi"),
        }
    }

    #[allow(dead_code)]
    fn kind_from_json(v: &Value) -> Option<Kind> {
        match v.as_str()? {
            "audio" | "Audio" => Some(Kind::Audio),
            "midi" | "MIDI" => Some(Kind::MIDI),
            _ => None,
        }
    }

    #[cfg(unix)]
    fn lv2_state_to_json(state: &[u8]) -> Value {
        json!(state)
    }

    #[cfg(unix)]
    fn lv2_state_from_json(v: &Value) -> Option<Vec<u8>> {
        v.as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_u64().map(|n| n as u8))
                    .collect::<Vec<_>>()
            })
            .filter(|bytes| !bytes.is_empty())
    }

    fn clap_state_from_json(v: &Value) -> Option<maolan_engine::clap::ClapPluginState> {
        serde_json::from_value(v.clone()).ok()
    }

    #[cfg(target_os = "macos")]
    fn au_state_from_json(v: &Value) -> Option<maolan_engine::au::AuPluginState> {
        if v.is_null() {
            return None;
        }
        serde_json::from_value(v.clone()).ok()
    }

    fn clap_state_from_json_resolved(
        v: &Value,
        session_root: &Path,
    ) -> Option<maolan_engine::clap::ClapPluginState> {
        let resolved = Self::resolve_collected_plugin_state_paths(v, session_root);
        serde_json::from_value(resolved).ok()
    }

    fn generic_plugin_parameter_value(
        &self,
        track_name: &str,
        clip_idx: Option<usize>,
        instance_id: usize,
        param: &PluginParameterInfo,
    ) -> f64 {
        let value = self
            .plugin_params
            .generic_plugin_param_values
            .get(&(
                track_name.to_string(),
                clip_idx,
                instance_id,
                param.param_id,
            ))
            .copied()
            .unwrap_or(param.default_value);
        if param.min.is_finite() && param.max.is_finite() && param.min < param.max {
            value.clamp(param.min, param.max)
        } else {
            value.clamp(0.0, 1.0)
        }
    }

    fn generic_plugin_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let Some(Show::GenericPluginView {
            track_name,
            clip_idx,
            instance_id,
            format,
            plugin_id,
            name,
        }) = self.modal.clone()
        else {
            return container(text("No plugin selected"))
                .padding(20)
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        };

        let parameters = {
            let state = self.state.read().expect("state lock poisoned");
            if let Some(clip_idx) = clip_idx {
                state
                    .plugin_parameters_by_clip
                    .get(&(track_name.clone(), clip_idx))
                    .and_then(|cache| cache.get(&instance_id))
                    .cloned()
            } else {
                state
                    .plugin_parameters_by_track
                    .get(&track_name)
                    .and_then(|cache| cache.get(&instance_id))
                    .cloned()
            }
        };

        let body: maolan_widgets::iced::Element<'_, Message> = match parameters {
            None => column![text("Loading parameters...").size(13)]
                .spacing(8)
                .into(),
            Some(parameters) if parameters.is_empty() => column![
                text("No editable parameters").size(13),
                text("This plugin did not expose host parameters.").size(12),
            ]
            .spacing(8)
            .into(),
            Some(parameters) => {
                let mut rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();
                for param in &parameters {
                    let value = self.generic_plugin_parameter_value(
                        &track_name,
                        clip_idx,
                        instance_id,
                        param,
                    );
                    let (min, max) = if param.min.is_finite()
                        && param.max.is_finite()
                        && param.min < param.max
                    {
                        (param.min as f32, param.max as f32)
                    } else {
                        (0.0, 1.0)
                    };
                    let slider_track = track_name.clone();
                    let slider_format = format.clone();
                    let param_id = param.param_id;
                    let slider = horizontal_slider(min..=max, value as f32, move |value| {
                        Message::GenericPluginParameterChanged {
                            track_name: slider_track.clone(),
                            clip_idx,
                            instance_id,
                            format: slider_format.clone(),
                            param_id,
                            value: f64::from(value),
                        }
                    })
                    .width(Length::Fill)
                    .height(Length::Fixed(14.0));
                    rows.push(
                        row![
                            text(param.name.clone())
                                .size(12)
                                .width(Length::FillPortion(2)),
                            text(format!("{:.3}", value))
                                .size(12)
                                .width(Length::Fixed(72.0)),
                            slider,
                        ]
                        .spacing(10)
                        .width(Length::Fill)
                        .into(),
                    );
                }
                scrollable(column(rows).spacing(10))
                    .height(Length::Fill)
                    .into()
            }
        };

        let mut actions = row![
            button("Refresh").on_press(Message::OpenGenericPluginUi {
                track_name: track_name.clone(),
                clip_idx,
                instance_id,
                format: format.clone(),
                plugin_id: plugin_id.clone(),
            }),
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary),
        ]
        .spacing(10);

        if format.eq_ignore_ascii_case("CLAP") {
            actions = actions.push(button("Native UI").on_press(Message::ShowClapPluginUi {
                track_name: track_name.clone(),
                clip_idx,
                instance_id,
                plugin_id,
            }));
        } else if format.eq_ignore_ascii_case("LV2") {
            #[cfg(unix)]
            {
                actions = actions.push(button("Native UI").on_press(Message::OpenLv2PluginUi {
                    track_name: track_name.clone(),
                    clip_idx,
                    instance_id,
                }));
            }
        }

        container(
            column![
                column![
                    text(name).size(18),
                    text(if let Some(clip_idx) = clip_idx {
                        format!(
                            "{} instance {} on {} clip {}",
                            format, instance_id, track_name, clip_idx
                        )
                    } else {
                        format!("{} instance {} on {}", format, instance_id, track_name)
                    })
                    .size(12),
                ]
                .spacing(3)
                .width(Length::Fill),
                body,
                actions,
            ]
            .spacing(14),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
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

    fn export_bit_depth_options(_formats: &[ExportFormat]) -> Vec<ExportBitDepth> {
        EXPORT_BIT_DEPTH_ALL.to_vec()
    }

    fn export_format_extension(format: ExportFormat) -> &'static str {
        match format {
            ExportFormat::Wav => "wav",
            ExportFormat::Flac => "flac",
            ExportFormat::Mp3 => "mp3",
            ExportFormat::Ogg => "ogg",
        }
    }

    /// File extension for an engine-side encode format, used to name the
    /// per-format temp files of the stems bounce.
    fn engine_format_extension(
        format: maolan_engine::wav_stream::AudioEncodeFormat,
    ) -> &'static str {
        match format {
            maolan_engine::wav_stream::AudioEncodeFormat::Wav(_) => "wav",
            maolan_engine::wav_stream::AudioEncodeFormat::Flac(_) => "flac",
            maolan_engine::wav_stream::AudioEncodeFormat::OggFlac(_) => "ogg",
            maolan_engine::wav_stream::AudioEncodeFormat::Mp3 => "mp3",
        }
    }

    fn export_base_path(path: PathBuf) -> PathBuf {
        let known_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "wav" | "flac" | "mp3" | "ogg"));
        if known_ext {
            path.with_extension("")
        } else {
            path
        }
    }

    fn sanitize_export_component(value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for ch in value.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        if out.is_empty() {
            "track".to_string()
        } else {
            out
        }
    }

    fn export_settings_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let last_message = self
            .state
            .read()
            .expect("state lock poisoned")
            .message
            .clone();
        let selected_formats = self.transfer.selected_formats();
        let bit_depth_options = Self::export_bit_depth_options(&selected_formats);
        let available_hw_out_ports = TransferState::available_hw_out_ports(&self.state);
        let hw_out_column_count = if available_hw_out_ports.len() > 16 {
            4
        } else if available_hw_out_ports.len() > 8 {
            2
        } else {
            1
        };
        let hw_out_rows_per_column = available_hw_out_ports
            .len()
            .div_ceil(hw_out_column_count.max(1));
        let selected_bit_depth = if bit_depth_options.contains(&self.transfer.export_bit_depth) {
            self.transfer.export_bit_depth
        } else {
            bit_depth_options
                .first()
                .copied()
                .unwrap_or(ExportBitDepth::Int24)
        };
        let stem_tracks: Vec<(String, bool, usize, bool)> = {
            fn visit(
                tracks: &[crate::state::Track],
                parent: Option<&str>,
                depth: usize,
                emitted: &mut std::collections::HashSet<String>,
                entries: &mut Vec<(String, bool, usize, bool)>,
            ) {
                for track in tracks.iter().filter(|track| {
                    track.name != crate::consts::state_ids::METRONOME_TRACK_ID
                        && (track.parent_track.as_deref() == parent
                            || (parent.is_none()
                                && track
                                    .parent_track
                                    .as_deref()
                                    .is_some_and(|name| !tracks.iter().any(|t| t.name == name))))
                }) {
                    if !emitted.insert(track.name.clone()) {
                        continue;
                    }
                    entries.push((track.name.clone(), track.muted, depth, track.is_folder));
                    visit(
                        tracks,
                        Some(track.name.as_str()),
                        depth + 1,
                        emitted,
                        entries,
                    );
                }
            }
            let state = self.state.read().expect("state lock poisoned");
            let mut entries = Vec::new();
            visit(
                &state.tracks,
                None,
                0,
                &mut std::collections::HashSet::new(),
                &mut entries,
            );
            entries
        };

        let body = container(
            scrollable(
                container(
                    column![
                        text("Export session").size(16),
                        row![
                            text("Formats:"),
                            checkbox(self.transfer.export_format_wav)
                                .label("WAV")
                                .on_toggle(Message::ExportFormatWavToggled),
                            checkbox(self.transfer.export_format_flac)
                                .label("FLAC")
                                .on_toggle(Message::ExportFormatFlacToggled),
                            checkbox(self.transfer.export_format_mp3)
                                .label("MP3")
                                .on_toggle(Message::ExportFormatMp3Toggled),
                            checkbox(self.transfer.export_format_ogg)
                                .label("OGG")
                                .on_toggle(Message::ExportFormatOggToggled),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Sample rate (Hz):"),
                            pick_list(
                                STANDARD_EXPORT_SAMPLE_RATES.to_vec(),
                                Some(self.transfer.export_sample_rate_hz),
                                Message::ExportSampleRateSelected
                            )
                            .placeholder("Choose sample rate")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Bit depth:"),
                            pick_list(
                                bit_depth_options,
                                Some(selected_bit_depth),
                                Message::ExportBitDepthSelected
                            )
                            .placeholder("Choose bit depth"),
                            text("Dither:"),
                            pick_list(
                                EXPORT_DITHER_ALL.to_vec(),
                                Some(self.transfer.export_dither),
                                Message::ExportDitherSelected
                            )
                            .placeholder("Choose dither"),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Render mode:"),
                            pick_list(
                                EXPORT_RENDER_MODE_ALL.to_vec(),
                                Some(self.transfer.export_render_mode),
                                Message::ExportRenderModeSelected
                            )
                            .placeholder("Choose render mode")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Range:"),
                            pick_list(
                                vec![
                                    ExportRange::Session,
                                    ExportRange::Loop,
                                    ExportRange::Punch,
                                    ExportRange::All,
                                ],
                                Some(self.transfer.export_range),
                                Message::ExportRangeSelected
                            )
                            .placeholder("Choose range")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        if matches!(self.transfer.export_render_mode, ExportRenderMode::Mixdown) {
                            container(
                                column![
                                    text("Export hw:out ports:"),
                                    if available_hw_out_ports.is_empty() {
                                        maolan_widgets::iced::Element::from(text(
                                            "No hardware output ports are available.",
                                        ))
                                    } else {
                                        maolan_widgets::iced::Element::from(row(
                                            available_hw_out_ports
                                                .chunks(hw_out_rows_per_column.max(1))
                                                .map(|ports| {
                                                    column(
                                                        ports
                                                            .iter()
                                                            .map(|port| {
                                                                checkbox(
                                                                    self.transfer.export_hw_out_ports
                                                                        .contains(port),
                                                                )
                                                                .label(format!(
                                                                    "hw:out {}",
                                                                    port + 1
                                                                ))
                                                                .on_toggle({
                                                                    let port = *port;
                                                                    move |enabled| {
                                                                        Message::ExportHwOutPortToggled(
                                                                            port, enabled,
                                                                        )
                                                                    }
                                                                })
                                                                .into()
                                                            })
                                                            .collect::<Vec<
                                                                maolan_widgets::iced::Element<'_, Message>,
                                                            >>(),
                                                    )
                                                    .spacing(6)
                                                    .width(Length::FillPortion(1))
                                                    .into()
                                                })
                                                .collect::<Vec<maolan_widgets::iced::Element<'_, Message>>>(),
                                        )
                                        .spacing(24)
                                        .width(Length::Fill))
                                    }
                                ]
                                .spacing(8),
                            )
                        } else {
                            container(
                                column![
                                    text("Tracks to export as stems:"),
                                    if stem_tracks.is_empty() {
                                        maolan_widgets::iced::Element::from(text(
                                            "No tracks in this session.",
                                        ))
                                    } else {
                                        maolan_widgets::iced::Element::from(
                                            column(
                                                stem_tracks
                                                    .iter()
                                                    .map(|(name, muted, depth, is_folder)| {
                                                        let mut label = String::new();
                                                        if *is_folder {
                                                            label.push_str("▼ ");
                                                        }
                                                        label.push_str(name);
                                                        if *muted {
                                                            label.push_str(" (muted)");
                                                        }
                                                        let entry: maolan_widgets::iced::Element<
                                                            '_,
                                                            Message,
                                                        > = checkbox(
                                                            self.transfer
                                                                .export_stem_track_selection
                                                                .contains(name),
                                                        )
                                                        .label(label)
                                                        .on_toggle({
                                                            let name = name.clone();
                                                            move |enabled| {
                                                                Message::ExportStemTrackToggled(
                                                                    name.clone(),
                                                                    enabled,
                                                                )
                                                            }
                                                        })
                                                        .into();
                                                        if *depth == 0 {
                                                            entry
                                                        } else {
                                                            row![
                                                                maolan_widgets::iced::widget::Space::new()
                                                                    .width(Length::Fixed(
                                                                        18.0 * *depth as f32,
                                                                    )),
                                                                entry
                                                            ]
                                                            .into()
                                                        }
                                                    })
                                                    .collect::<Vec<
                                                        maolan_widgets::iced::Element<'_, Message>,
                                                    >>(),
                                            )
                                            .spacing(6),
                                        )
                                    },
                                    text(
                                        "Stem export writes one channel per track output port. Muted tracks are skipped."
                                    ),
                                ]
                                .spacing(8),
                            )
                        },
                        checkbox(self.transfer.export_realtime_fallback)
                            .label("Real-time fallback render")
                            .on_toggle(Message::ExportRealtimeFallbackToggled),
                        row![
                            checkbox(self.transfer.export_master_limiter)
                                .label("Master limiter")
                                .on_toggle(Message::ExportMasterLimiterToggled),
                            text("Ceiling (dBTP):"),
                            text_input("-1.0", &self.transfer.export_master_limiter_ceiling_input)
                                .on_input(Message::ExportMasterLimiterCeilingInput)
                                .width(Length::Fixed(110.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        checkbox(self.transfer.export_normalize)
                            .label("Normalize")
                            .on_toggle(Message::ExportNormalizeToggled),
                        if self.transfer.export_normalize {
                            container(
                                column![
                                    row![
                                        text("Mode:"),
                                        pick_list(
                                            EXPORT_NORMALIZE_MODE_ALL.to_vec(),
                                            Some(self.transfer.export_normalize_mode),
                                            Message::ExportNormalizeModeSelected
                                        )
                                        .placeholder("Choose mode")
                                        .width(Length::Fixed(180.0)),
                                    ]
                                    .spacing(10)
                                    .align_y(maolan_widgets::iced::Alignment::Center),
                                    if matches!(
                                        self.transfer.export_normalize_mode,
                                        ExportNormalizeMode::Peak
                                    ) {
                                        row![
                                            text("Target (dBFS):"),
                                            text_input("0.0", &self.transfer.export_normalize_dbfs_input)
                                                .on_input(Message::ExportNormalizeDbfsInput)
                                                .width(Length::Fixed(120.0)),
                                        ]
                                        .spacing(10)
                                        .align_y(maolan_widgets::iced::Alignment::Center)
                                    } else {
                                        row![
                                            text("Target (LUFS):"),
                                            text_input("-23.0", &self.transfer.export_normalize_lufs_input)
                                                .on_input(Message::ExportNormalizeLufsInput)
                                                .width(Length::Fixed(120.0)),
                                            text("TP ceiling (dBTP):"),
                                            text_input("-1.0", &self.transfer.export_normalize_dbtp_input)
                                                .on_input(Message::ExportNormalizeDbtpInput)
                                                .width(Length::Fixed(120.0)),
                                        ]
                                        .spacing(10)
                                        .align_y(maolan_widgets::iced::Alignment::Center)
                                    },
                                    if matches!(
                                        self.transfer.export_normalize_mode,
                                        ExportNormalizeMode::Loudness
                                    ) {
                                        checkbox(self.transfer.export_normalize_tp_limiter)
                                            .label("Use true-peak limiter")
                                            .on_toggle(Message::ExportNormalizeLimiterToggled)
                                    } else {
                                        checkbox(false).label("")
                                    }
                                ]
                                .spacing(8),
                            )
                        } else {
                            container(row![text("")])
                        },
                        row![
                            button("Export").on_press(Message::ExportSettingsConfirm),
                            button("Cancel")
                                .on_press(Message::Cancel)
                                .style(button::secondary),
                        ]
                        .spacing(10),
                        text("Use standard sample rates for broad compatibility."),
                    ]
                    .align_x(maolan_widgets::iced::Alignment::Start)
                    .spacing(12),
                )
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center);

        column![
            body,
            container(last_message_status_text(&last_message))
                .width(Length::Fill)
                .padding([0, 20]),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    fn preferences_auto_device_option() -> PreferencesDeviceOption {
        PreferencesDeviceOption {
            id: PREF_DEVICE_AUTO_ID.to_string(),
            label: "Auto".to_string(),
        }
    }

    fn preferences_selected_device_option(
        options: &[PreferencesDeviceOption],
        selected_id: Option<&str>,
    ) -> Option<PreferencesDeviceOption> {
        let selected_id = selected_id.unwrap_or(PREF_DEVICE_AUTO_ID);
        options.iter().find(|opt| opt.id == selected_id).cloned()
    }

    fn preferences_output_device_options(&self) -> Vec<PreferencesDeviceOption> {
        let mut options = vec![Self::preferences_auto_device_option()];
        let state = self.state.read().expect("state lock poisoned");
        #[cfg(unix)]
        {
            options.extend(state.available_hw.iter().map(|hw| PreferencesDeviceOption {
                id: hw.id.clone(),
                label: hw.label.clone(),
            }));
        }
        #[cfg(not(unix))]
        {
            options.extend(state.available_hw.iter().map(|hw| PreferencesDeviceOption {
                id: hw.clone(),
                label: hw.clone(),
            }));
        }
        options
    }

    fn preferences_input_device_options(&self) -> Vec<PreferencesDeviceOption> {
        let mut options = vec![Self::preferences_auto_device_option()];
        let state = self.state.read().expect("state lock poisoned");
        #[cfg(unix)]
        {
            options.extend(
                state
                    .available_input_hw
                    .iter()
                    .map(|hw| PreferencesDeviceOption {
                        id: hw.id.clone(),
                        label: hw.label.clone(),
                    }),
            );
        }
        #[cfg(target_os = "windows")]
        {
            options.extend(
                state
                    .available_input_hw
                    .iter()
                    .map(|hw| PreferencesDeviceOption {
                        id: hw.clone(),
                        label: hw.clone(),
                    }),
            );
        }
        options
    }

    fn apply_preferred_devices_to_state(state: &mut StateData, prefs: &AppPreferences) {
        #[cfg(any(unix, target_os = "windows"))]
        {
            let bits = if AUDIO_BIT_DEPTH_OPTIONS.contains(&prefs.default_audio_bit_depth) {
                prefs.default_audio_bit_depth
            } else {
                audio_defaults::BIT_DEPTH
            };
            state.oss_bits = bits;
        }
        if let Some(device_id) = prefs.default_output_device_id.as_deref() {
            #[cfg(unix)]
            if let Some(selected) = state
                .available_hw
                .iter()
                .find(|hw| hw.id == device_id)
                .cloned()
            {
                state.selected_hw = Some(selected);
            }
            #[cfg(not(unix))]
            if state.available_hw.iter().any(|hw| hw == device_id) {
                state.selected_hw = Some(device_id.to_string());
            }
        }
        if let Some(device_id) = prefs.default_input_device_id.as_deref() {
            #[cfg(unix)]
            if let Some(selected) = state
                .available_input_hw
                .iter()
                .find(|hw| hw.id == device_id)
                .cloned()
            {
                state.selected_input_hw = Some(selected);
            }
            #[cfg(target_os = "windows")]
            if state.available_input_hw.iter().any(|hw| hw == device_id) {
                state.selected_input_hw = Some(device_id.to_string());
            }
        }
        #[cfg(unix)]
        if let Some(selected) = state.selected_hw.as_ref()
            && let Some(bits) = selected.preferred_bits()
        {
            state.oss_bits = bits;
        }
        #[cfg(target_os = "windows")]
        if let Some(selected) = state.selected_hw.as_ref() {
            state.oss_bits = crate::state::discover_windows_output_bit_depths(selected)
                .first()
                .copied()
                .unwrap_or(state.oss_bits);
        }
    }

    fn preferences_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let output_options = self.preferences_output_device_options();
        let selected_output = Self::preferences_selected_device_option(
            &output_options,
            self.prefs_default_output_device_id.as_deref(),
        );
        let input_options = self.preferences_input_device_options();
        let selected_input = Self::preferences_selected_device_option(
            &input_options,
            self.prefs_default_input_device_id.as_deref(),
        );
        let mut preferences_column = Column::new()
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12);
        preferences_column = preferences_column.push(text("Preferences").size(16));
        preferences_column = preferences_column.push(
            row![
                checkbox(self.prefs_osc_enabled)
                    .label("Enable OSC")
                    .on_toggle(Message::PreferencesOscEnabledToggled),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("MIDI timecode (MTC):"),
                horizontal_multi_toggler(
                    ["Off", "Follow", "Master"],
                    match self.prefs_midi_timecode_master {
                        Some(true) => 2,
                        Some(false) => 1,
                        None => 0,
                    },
                    |index| {
                        Message::PreferencesMidiTimecodeModeSelected(match index {
                            2 => Some(true),
                            1 => Some(false),
                            _ => None,
                        })
                    },
                )
                .label_position(LabelPosition::Right),
                text("Frame rate:"),
                pick_list(
                    [
                        FrameRate::Fps24,
                        FrameRate::Fps25,
                        FrameRate::Fps2997Drop,
                        FrameRate::Fps30,
                    ],
                    Some(self.prefs_midi_timecode_frame_rate),
                    Message::PreferencesMidiTimecodeFrameRateSelected,
                )
                .width(Length::Fixed(220.0)),
                text("Offset (seconds):"),
                text_input("0", &self.prefs_midi_timecode_offset_input)
                    .on_input(Message::PreferencesMidiTimecodeOffsetChanged)
                    .width(Length::Fixed(90.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("MIDI Clock:"),
                horizontal_multi_toggler(
                    ["Off", "Follow", "Master"],
                    match self.prefs_midi_clock_master {
                        Some(true) => 2,
                        Some(false) => 1,
                        None => 0,
                    },
                    |index| {
                        Message::PreferencesMidiClockModeSelected(match index {
                            2 => Some(true),
                            1 => Some(false),
                            _ => None,
                        })
                    },
                )
                .label_position(LabelPosition::Right),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default export sample rate (Hz):"),
                pick_list(
                    STANDARD_EXPORT_SAMPLE_RATES.to_vec(),
                    Some(self.prefs_export_sample_rate_hz),
                    Message::PreferencesSampleRateSelected
                )
                .placeholder("Choose sample rate")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default clip snap mode:"),
                pick_list(
                    SNAP_MODE_ALL.to_vec(),
                    Some(self.prefs_snap_mode),
                    Message::PreferencesSnapModeSelected
                )
                .placeholder("Choose snap mode")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default MIDI snap mode:"),
                pick_list(
                    SNAP_MODE_ALL.to_vec(),
                    Some(self.prefs_midi_snap_mode),
                    Message::PreferencesMidiSnapModeSelected
                )
                .placeholder("Choose snap mode")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        #[cfg(unix)]
        {
            preferences_column = preferences_column.push(
                row![
                    text("Default bit depth:"),
                    pick_list(
                        AUDIO_BIT_DEPTH_OPTIONS.to_vec(),
                        Some(self.prefs_audio_bit_depth),
                        Message::PreferencesBitDepthSelected
                    )
                    .placeholder("Choose bit depth")
                    .width(Length::Fixed(220.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
            );
        }
        if platform_caps::HAS_SEPARATE_AUDIO_INPUT_DEVICE {
            preferences_column = preferences_column.push(
                row![
                    text("Default input device:"),
                    pick_list(
                        input_options,
                        selected_input,
                        Message::PreferencesInputDeviceSelected
                    )
                    .placeholder("Choose input device")
                    .width(Length::Fixed(320.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
            );
        } else {
            preferences_column = preferences_column.push(
                row![text("")]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
            );
        }
        preferences_column = preferences_column.push(
            row![
                text("Default output device:"),
                pick_list(
                    output_options,
                    selected_output,
                    Message::PreferencesOutputDeviceSelected
                )
                .placeholder("Choose output device")
                .width(Length::Fixed(320.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                button("Save").on_press(Message::PreferencesSave),
                button("Cancel")
                    .on_press(Message::Cancel)
                    .style(button::secondary),
            ]
            .spacing(10),
        );
        container(preferences_column)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }

    fn generate_audio_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_ready = self.session_dir.is_some();
        let progress_label = if self.generate.generate_audio_in_progress {
            if let Some(operation) = self.generate.generate_audio_operation.as_deref() {
                format!(
                    "{} ({:.0}%)",
                    operation,
                    (self.generate.generate_audio_progress * 100.0).clamp(0.0, 100.0)
                )
            } else {
                format!(
                    "Generating ({:.0}%)",
                    (self.generate.generate_audio_progress * 100.0).clamp(0.0, 100.0)
                )
            }
        } else {
            "Open or save a session before generating audio.".to_string()
        };
        let prompt_label = "Lyrics";
        let generate_button = if self.generate.generate_audio_in_progress || !session_ready {
            button("Generate")
        } else {
            button("Generate").on_press(Message::GenerateAudioSubmit)
        };
        let cancel_button = if self.generate.generate_audio_in_progress {
            button("Cancel")
                .on_press(Message::GenerateAudioCancel)
                .style(button::danger)
        } else {
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary)
        };

        container(
            scrollable(
                column![
                    text("Generate Audio").size(16),
                    row![
                        text("Model:"),
                        pick_list(
                            GenerateAudioModelOption::ALL.to_vec(),
                            Some(self.generate.generate_audio_model),
                            Message::GenerateAudioModelSelected
                        )
                        .placeholder("Choose model")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    if self
                        .generate
                        .generate_audio_model
                        .uses_acestep_lm_selector()
                    {
                        row![
                            text("LM:"),
                            pick_list(
                                GenerateAudioAceStepLmOption::ALL.to_vec(),
                                Some(self.generate.generate_audio_acestep_lm),
                                Message::GenerateAudioAceStepLmSelected
                            )
                            .placeholder("Choose LM")
                            .width(Length::Fill),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center)
                    } else {
                        row![]
                    },
                    text_editor(&self.generate.generate_audio_prompt_editor)
                        .on_action(Message::GenerateAudioPromptAction)
                        .height(Length::Fixed(120.0))
                        .placeholder(prompt_label),
                    text_input("Tags (optional)", &self.generate.generate_audio_tags_input)
                        .on_input(Message::GenerateAudioTagsInput)
                        .width(Length::Fill),
                    row![
                        text("Backend:"),
                        pick_list(
                            BurnBackendOption::ALL.to_vec(),
                            Some(self.generate.generate_audio_backend),
                            Message::GenerateAudioBackendSelected
                        )
                        .placeholder("Choose backend")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Key:"),
                        pick_list(
                            NoteName::ALL.to_vec(),
                            Some(self.generate.generate_audio_key_root),
                            Message::GenerateAudioKeyRootChanged
                        )
                        .placeholder("Root")
                        .width(Length::Fill),
                        pick_list(
                            KeyMode::ALL.to_vec(),
                            Some(self.generate.generate_audio_key_mode),
                            Message::GenerateAudioKeyModeChanged
                        )
                        .placeholder("Mode")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("CFG scale"),
                        number_input_f32(
                            &self.generate.generate_audio_cfg_scale_input,
                            0.0..=20.0,
                            0.1,
                            Message::GenerateAudioCfgScaleInput
                        ),
                        text("Steps:"),
                        number_input(
                            &self.generate.generate_audio_steps_input,
                            1..=50,
                            Message::GenerateAudioStepsInput
                        ),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seconds total:"),
                        number_input(
                            &self.generate.generate_audio_seconds_total_input,
                            1..=600,
                            Message::GenerateAudioSecondsTotalInput
                        ),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    text(progress_label),
                    if self.generate.generate_audio_in_progress {
                        container(progress_bar(
                            0.0..=1.0,
                            self.generate.generate_audio_progress.clamp(0.0, 1.0),
                        ))
                        .width(Length::Fill)
                    } else {
                        container(progress_bar(0.0..=1.0, 0.0)).width(Length::Fill)
                    },
                    row![generate_button, cancel_button].spacing(10),
                ]
                .align_x(maolan_widgets::iced::Alignment::Start)
                .spacing(12),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(12)
        .width(Length::Fixed(360.0))
        .height(Length::Fill)
        .into()
    }

    fn generate_midi_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_ready = self.session_dir.is_some();
        let progress_label = if self.generate.generate_midi_in_progress {
            if let Some(operation) = self.generate.generate_midi_operation.as_deref() {
                format!(
                    "{} ({:.0}%)",
                    operation,
                    (self.generate.generate_midi_progress * 100.0).clamp(0.0, 100.0)
                )
            } else {
                format!(
                    "Generating ({:.0}%)",
                    (self.generate.generate_midi_progress * 100.0).clamp(0.0, 100.0)
                )
            }
        } else {
            "Open or save a session before generating MIDI.".to_string()
        };
        let generate_button = if self.generate.generate_midi_in_progress || !session_ready {
            button("Generate")
        } else {
            button("Generate").on_press(Message::GenerateMidiSubmit)
        };
        let cancel_button = if self.generate.generate_midi_in_progress {
            button("Cancel")
                .on_press(Message::GenerateMidiCancel)
                .style(button::danger)
        } else {
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary)
        };

        let model_specific_inputs: maolan_widgets::iced::Element<'_, Message> =
            match self.generate.generate_midi_model {
                GenerateMidiModelOption::TextToMidi => column![
                    row![
                        text("Length (s):"),
                        text_input("10", &self.generate.generate_midi_length_seconds_input)
                            .on_input(Message::GenerateMidiLengthSecondsInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seed:"),
                        text_input("0", &self.generate.generate_midi_seed_input)
                            .on_input(Message::GenerateMidiSeedInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                ]
                .spacing(12)
                .into(),
                GenerateMidiModelOption::MidiLlm => column![
                    row![
                        text("Max tokens:"),
                        text_input("1024", &self.generate.generate_midi_max_tokens_input)
                            .on_input(Message::GenerateMidiMaxTokensInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Top-p:"),
                        text_input("0.98", &self.generate.generate_midi_top_p_input)
                            .on_input(Message::GenerateMidiTopPInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seed:"),
                        text_input("0", &self.generate.generate_midi_seed_input)
                            .on_input(Message::GenerateMidiSeedInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                ]
                .spacing(12)
                .into(),
            };

        container(
            scrollable(
                column![
                    text("Generate MIDI").size(16),
                    row![
                        text("Model:"),
                        pick_list(
                            GenerateMidiModelOption::ALL.to_vec(),
                            Some(self.generate.generate_midi_model),
                            Message::GenerateMidiModelSelected
                        )
                        .placeholder("Choose model")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    text_editor(&self.generate.generate_midi_prompt_editor)
                        .on_action(Message::GenerateMidiPromptAction)
                        .height(Length::Fixed(120.0))
                        .placeholder("Prompt"),
                    row![
                        text("Backend:"),
                        pick_list(
                            BurnBackendOption::ALL.to_vec(),
                            Some(self.generate.generate_midi_backend),
                            Message::GenerateMidiBackendSelected
                        )
                        .placeholder("Choose backend")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Key:"),
                        pick_list(
                            NoteName::ALL.to_vec(),
                            Some(self.generate.generate_midi_key_root),
                            Message::GenerateMidiKeyRootChanged
                        )
                        .placeholder("Root")
                        .width(Length::Fill),
                        pick_list(
                            KeyMode::ALL.to_vec(),
                            Some(self.generate.generate_midi_key_mode),
                            Message::GenerateMidiKeyModeChanged
                        )
                        .placeholder("Mode")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("BPM:"),
                        text_input("120", &self.generate.generate_midi_bpm_input)
                            .on_input(Message::GenerateMidiBpmInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Time signature:"),
                        text_input("4", &self.generate.generate_midi_time_signature_num_input)
                            .on_input(Message::GenerateMidiTimeSignatureNumInput)
                            .width(Length::Fill),
                        text("/"),
                        text_input("4", &self.generate.generate_midi_time_signature_denom_input)
                            .on_input(Message::GenerateMidiTimeSignatureDenomInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    model_specific_inputs,
                    text(progress_label),
                    if self.generate.generate_midi_in_progress {
                        container(progress_bar(
                            0.0..=1.0,
                            self.generate.generate_midi_progress.clamp(0.0, 1.0),
                        ))
                        .width(Length::Fill)
                    } else {
                        container(progress_bar(0.0..=1.0, 0.0)).width(Length::Fill)
                    },
                    row![generate_button, cancel_button].spacing(10),
                ]
                .align_x(maolan_widgets::iced::Alignment::Start)
                .spacing(12),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(12)
        .width(Length::Fixed(360.0))
        .height(Length::Fill)
        .into()
    }

    fn session_metadata_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        container(
            column![
                text("Session Metadata").size(16),
                row![
                    text("Author:"),
                    text_input("Author", &state.session_author)
                        .on_input(Message::SessionMetadataAuthorInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Album:"),
                    text_input("Album", &state.session_album)
                        .on_input(Message::SessionMetadataAlbumInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Year:"),
                    text_input("Year", &state.session_year)
                        .on_input(Message::SessionMetadataYearInput)
                        .width(Length::Fixed(120.0)),
                    text("Track #:"),
                    text_input("Track number", &state.session_track_number)
                        .on_input(Message::SessionMetadataTrackNumberInput)
                        .width(Length::Fixed(120.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Genre:"),
                    text_input("Genre", &state.session_genre)
                        .on_input(Message::SessionMetadataGenreInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Song scale:"),
                    pick_list(
                        PIANO_SCALE_ROOT_ALL.to_vec(),
                        Some(state.piano_scale_root),
                        Message::PianoScaleRootSelected
                    )
                    .width(Length::Fixed(90.0)),
                    pick_list(
                        crate::message::PianoScale::ALL.to_vec(),
                        Some(state.piano_scale),
                        Message::PianoScaleSelected,
                    )
                    .width(Length::Fixed(190.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    button("Save").on_press(Message::SessionMetadataSave),
                    button("Cancel")
                        .on_press(Message::Cancel)
                        .style(button::secondary),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    fn branch_manager_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let mut branches: Vec<String> = Vec::new();
        if let Some(session_dir) = self.session_dir.as_ref() {
            if let Ok(entries) = std::fs::read_dir(session_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && let Some(name) = path.file_stem().and_then(|s| s.to_str())
                        && let Some(ext) = path.extension().and_then(|s| s.to_str())
                        && ext == "json"
                        && name != ".maolan"
                    {
                        branches.push(name.to_string());
                    }
                }
            }
            branches.sort();
        }

        let current = self.session_branch.clone();
        let mut branch_rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();
        for branch in branches {
            if branch == current {
                branch_rows.push(
                    row![text(format!("{} (current)", branch)).width(Length::Fill),]
                        .spacing(4)
                        .align_y(maolan_widgets::iced::Alignment::Center)
                        .into(),
                );
            } else {
                branch_rows.push(
                    row![
                        text(branch.clone()).width(Length::Fill),
                        button("Switch")
                            .on_press(Message::BranchSwitch(branch.clone()))
                            .style(button::secondary),
                        button("Tracks")
                            .on_press(Message::Show(Show::BranchTrackList(branch.clone())))
                            .style(button::secondary),
                        button("Merge")
                            .on_press(Message::BranchMerge(branch.clone()))
                            .style(button::secondary),
                        button("Reset")
                            .on_press(Message::BranchResetHard(branch.clone()))
                            .style(button::danger),
                    ]
                    .spacing(4)
                    .align_y(maolan_widgets::iced::Alignment::Center)
                    .into(),
                );
            }
        }

        let content = column![
            text("Branches").size(16),
            text(format!("Current: {}", current)),
            text("Existing branches:"),
            column(branch_rows).spacing(6).width(Length::Fixed(400.0)),
            row![
                text_input("new branch name", &self.session_ops.pending_branch_input)
                    .on_input(Message::BranchInput)
                    .width(Length::Fixed(200.0)),
                button("Create").on_press(Message::BranchCreate(
                    self.session_ops.pending_branch_input.clone()
                ))
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary),
        ]
        .align_x(maolan_widgets::iced::Alignment::Start)
        .spacing(12);

        container(content)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }

    fn branch_track_list_view(&self, branch: &str) -> maolan_widgets::iced::Element<'_, Message> {
        let mut track_rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();

        if let Some(session_dir) = self.session_dir.as_ref() {
            let branch_file = session_dir.join(format!("{}.json", branch));
            if branch_file.exists()
                && let Ok(file) = std::fs::File::open(&branch_file)
            {
                let reader = std::io::BufReader::new(file);
                if let Ok(json) = serde_json::from_reader::<_, serde_json::Value>(reader)
                    && let Some(tracks) = json.get("tracks").and_then(|v| v.as_array())
                {
                    for track in tracks {
                        if let Some(name) =
                            track.get("name").and_then(|v| v.as_str()).map(String::from)
                        {
                            track_rows.push(
                                row![
                                    text(name.clone()).width(Length::Fill),
                                    button("Copy")
                                        .on_press(Message::BranchCopyTrack {
                                            branch: branch.to_string(),
                                            track_name: name,
                                        })
                                        .style(button::secondary),
                                ]
                                .spacing(10)
                                .align_y(maolan_widgets::iced::Alignment::Center)
                                .into(),
                            );
                        }
                    }
                }
            }
        }

        let content = column![
            text(format!("Tracks in '{}'", branch)).size(16),
            column(track_rows).spacing(6).width(Length::Fixed(400.0)),
            button("Back")
                .on_press(Message::Show(Show::BranchManager))
                .style(button::secondary),
        ]
        .align_x(maolan_widgets::iced::Alignment::Start)
        .spacing(12);

        container(content)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }

    fn autosave_recovery_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_label = self
            .session_ops
            .pending_recovery_session_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "<unknown session>".to_string());
        container(
            column![
                text("Autosave Recovery").size(16),
                text(format!(
                    "A newer autosave snapshot was found for:\n{}",
                    session_label
                )),
                row![
                    button("Recover Latest").on_press(Message::RecoverAutosaveSnapshot),
                    button("Ignore").on_press(Message::RecoverAutosaveIgnore),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    fn about_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        container(
            column![
                text("Maolan DAW").size(20),
                text(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(12),
                text("License: BSD 2-Clause License").size(12),
                button(text("https://maolan.rs").color(Color::from_rgb(0.36, 0.66, 0.98)))
                    .on_press(Message::OpenUrl("https://maolan.rs".to_string()))
                    .style(button::text),
                button("Close")
                    .on_press(Message::Cancel)
                    .style(button::secondary),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    fn track_color_view(&self, track_name: String) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|t| t.name == track_name);
        let current_color = track
            .and_then(|t| t.color)
            .unwrap_or(Color::from_rgb(0.5, 0.5, 0.5));
        drop(state);
        let color_track_name = track_name.clone();
        container(
            column![
                text(format!("Color for {}", track_name)).size(16),
                color_picker_with_change(
                    true,
                    current_color,
                    container("").width(Length::Fill).height(Length::Fill),
                    Message::TrackColorClear(track_name),
                    move |_color| Message::Cancel,
                    move |color| Message::TrackColorChanged {
                        track_name: color_track_name.clone(),
                        color: Some(color),
                    },
                ),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    fn mpe_config_view(&self, track_name: String) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let Some(track) = state.tracks.iter().find(|t| t.name == track_name) else {
            drop(state);
            return container(text("Track not found"))
                .style(|_theme| crate::style::app_background())
                .padding(20)
                .into();
        };
        let mpe_state = track.mpe_state.clone();
        let lower_member_count = mpe_state
            .lower()
            .map(|z| z.member_channels.clone().count() as u8)
            .unwrap_or(0);
        let upper_member_count = mpe_state
            .upper()
            .map(|z| z.member_channels.clone().count() as u8)
            .unwrap_or(0);
        let lower_sensitivity = mpe_state
            .lower()
            .map(|z| z.manager_pitch_bend_semitones)
            .unwrap_or(maolan_engine::midi::mpe::MpeZone::DEFAULT_MANAGER_PITCH_BEND_SEMITONES);
        let upper_sensitivity = mpe_state
            .upper()
            .map(|z| z.manager_pitch_bend_semitones)
            .unwrap_or(maolan_engine::midi::mpe::MpeZone::DEFAULT_MANAGER_PITCH_BEND_SEMITONES);
        drop(state);

        let count_options: Vec<u8> = (0..=15).collect();
        let sensitivity_options: Vec<u8> = (0..=96).collect();
        let track_name_lower_count = track_name.clone();
        let track_name_lower_sens = track_name.clone();
        let track_name_upper_count = track_name.clone();
        let track_name_upper_sens = track_name.clone();

        container(
            column![
                text(format!("MPE Configuration for {}", track_name)).size(16),
                row![
                    text("Lower").width(Length::Fixed(80.0)),
                    text("member channels"),
                    pick_list(
                        count_options.clone(),
                        Some(lower_member_count),
                        move |count| Message::MpeConfigSetZone {
                            track_name: track_name_lower_count.clone(),
                            manager_channel: 0,
                            member_count: count,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                    text("pitch-bend semitones"),
                    pick_list(
                        sensitivity_options.clone(),
                        Some(lower_sensitivity),
                        move |semitones| Message::MpeConfigSetPitchBendSensitivity {
                            track_name: track_name_lower_sens.clone(),
                            channel: 0,
                            semitones,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Upper").width(Length::Fixed(80.0)),
                    text("member channels"),
                    pick_list(
                        count_options.clone(),
                        Some(upper_member_count),
                        move |count| Message::MpeConfigSetZone {
                            track_name: track_name_upper_count.clone(),
                            manager_channel: 15,
                            member_count: count,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                    text("pitch-bend semitones"),
                    pick_list(
                        sensitivity_options.clone(),
                        Some(upper_sensitivity),
                        move |semitones| Message::MpeConfigSetPitchBendSensitivity {
                            track_name: track_name_upper_sens.clone(),
                            channel: 15,
                            semitones,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                text("Set member channels to 0 to disable a zone.").size(12),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(16),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    fn unsaved_changes_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_label = self
            .session_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled session".to_string());
        container(
            column![
                text("Unsaved Changes").size(16),
                text(format!(
                    "Session has unsaved changes:\n{}\n\nSave before closing, discard changes, or cancel.",
                    session_label
                )),
                row![
                    button("Save").on_press(Message::ConfirmCloseSave),
                    button("Discard").on_press(Message::ConfirmCloseDiscard),
                    button("Cancel").on_press(Message::ConfirmCloseCancel),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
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
mod tests {
    use super::*;
    #[cfg(unix)]
    use maolan_engine::message::PluginGraphNode;
    #[cfg(unix)]
    use std::path::PathBuf;
    use std::sync::{LazyLock, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    static AUDIO_PEAK_TEST_GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[cfg(unix)]
    fn test_jack_graph() -> maolan_engine::message::JackGraphInfo {
        use maolan_engine::message::{JackConnectionInfo, JackGraphInfo, JackPortInfo};
        JackGraphInfo {
            ports: vec![
                JackPortInfo {
                    name: "system:capture_1".to_string(),
                    kind: Kind::Audio,
                    is_input: false,
                    is_output: true,
                    is_physical: true,
                    is_maolan: false,
                },
                JackPortInfo {
                    name: "maolan:in_1".to_string(),
                    kind: Kind::Audio,
                    is_input: true,
                    is_output: false,
                    is_physical: false,
                    is_maolan: true,
                },
            ],
            connections: vec![JackConnectionInfo {
                source: "system:capture_1".to_string(),
                destination: "maolan:in_1".to_string(),
            }],
        }
    }

    #[cfg(unix)]
    fn select_non_jack_backend(state: &mut crate::state::StateData) {
        if let Some(backend) = state
            .available_backends
            .iter()
            .find(|backend| !matches!(backend, crate::state::AudioBackendOption::Jack))
            .cloned()
        {
            state.selected_backend = backend;
        }
    }

    #[test]
    fn normalize_recent_session_paths_trims_deduplicates_and_limits() {
        let paths = vec![
            "  /a  ".to_string(),
            "".to_string(),
            "/b".to_string(),
            "/a".to_string(),
            "   ".to_string(),
        ];

        let normalized = Maolan::normalize_recent_session_paths(paths);
        assert_eq!(normalized, vec!["/a".to_string(), "/b".to_string()]);
        assert!(normalized.len() <= crate::consts::gui_mod::MAX_RECENT_SESSIONS);
    }

    #[test]
    #[cfg(unix)]
    fn kind_json_roundtrip_rejects_unknown_values() {
        assert_eq!(
            Maolan::kind_from_json(&Maolan::kind_to_json(Kind::Audio)),
            Some(Kind::Audio)
        );
        assert_eq!(
            Maolan::kind_from_json(&Maolan::kind_to_json(Kind::MIDI)),
            Some(Kind::MIDI)
        );
        assert_eq!(
            Maolan::kind_from_json(&Value::String("other".to_string())),
            None
        );
        assert_eq!(
            Maolan::kind_from_json(&Value::String("Audio".to_string())),
            Some(Kind::Audio)
        );
        assert_eq!(
            Maolan::kind_from_json(&Value::String("MIDI".to_string())),
            Some(Kind::MIDI)
        );
    }

    #[test]
    #[cfg(unix)]
    fn plugin_node_from_json_with_runtime_nodes_maps_only_matching_runtime_formats() {
        let runtime_nodes = vec![
            PluginGraphNode::Lv2PluginInstance(10),
            PluginGraphNode::ClapPluginInstance(11),
        ];

        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(
                &json!({"type": "plugin", "plugin_index": 0}),
                &runtime_nodes
            ),
            Some(PluginGraphNode::Lv2PluginInstance(10))
        );
        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(
                &json!({"type": "clap_plugin", "plugin_index": 1}),
                &runtime_nodes
            ),
            Some(PluginGraphNode::ClapPluginInstance(11))
        );
        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(
                &json!({"type": "plugin", "plugin_index": 1}),
                &runtime_nodes
            ),
            None
        );
        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(
                &json!({"type": "clap_plugin", "plugin_index": 0}),
                &runtime_nodes
            ),
            None
        );
        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(&json!("TrackInput"), &runtime_nodes),
            Some(PluginGraphNode::TrackInput)
        );
        assert_eq!(
            Maolan::plugin_node_from_json_with_runtime_nodes(&json!("TrackOutput"), &runtime_nodes),
            Some(PluginGraphNode::TrackOutput)
        );
    }

    #[test]
    #[cfg(unix)]
    fn plugin_graph_snapshot_resolves_portable_clap_plugin_id() {
        let graph = json!({
            "plugins": [{
                "format": "CLAP",
                "uri": "rs.maolan.synth",
                "state": null
            }],
            "connections": [{
                "from_node": {"type": "clap_plugin", "plugin_index": 0},
                "from_port": 0,
                "to_node": {"type": "track_output"},
                "to_port": 0,
                "kind": "audio"
            }]
        });
        let clap_plugins = vec![maolan_engine::clap::ClapPluginInfo {
            id: "rs.maolan.synth".to_string(),
            name: "Maolan Synth".to_string(),
            path: "/home/meka/.clap/Maolan.clap::rs.maolan.synth".to_string(),
            capabilities: None,
        }];

        let (plugins, connections) =
            Maolan::plugin_graph_snapshot_from_json(Some(&graph), &[], &[], &clap_plugins, &[]);

        assert_eq!(plugins.len(), 1);
        assert_eq!(
            plugins[0].uri,
            "/home/meka/.clap/Maolan.clap::rs.maolan.synth"
        );
        assert_eq!(plugins[0].plugin_id, "rs.maolan.synth");
        assert_eq!(plugins[0].name, "Maolan Synth");
        assert_eq!(connections.len(), 1);
        assert_eq!(
            connections[0].from_node,
            PluginGraphNode::ClapPluginInstance(0)
        );
        assert_eq!(connections[0].to_node, PluginGraphNode::TrackOutput);
    }

    #[test]
    #[cfg(unix)]
    fn plugin_node_to_json_serializes_track_and_plugin_nodes() {
        let mut id_to_index = std::collections::HashMap::new();
        id_to_index.insert(7usize, 2usize);

        assert_eq!(
            Maolan::plugin_node_to_json(&PluginGraphNode::TrackInput, &id_to_index),
            Some(json!({"type":"track_input"}))
        );
        assert_eq!(
            Maolan::plugin_node_to_json(&PluginGraphNode::TrackOutput, &id_to_index),
            Some(json!({"type":"track_output"}))
        );
        #[cfg(unix)]
        assert_eq!(
            Maolan::plugin_node_to_json(&PluginGraphNode::Lv2PluginInstance(7), &id_to_index),
            Some(json!({"type":"plugin","plugin_index":2}))
        );
        assert_eq!(
            Maolan::plugin_node_to_json(&PluginGraphNode::Vst3PluginInstance(7), &id_to_index),
            Some(json!({"type":"vst3_plugin","plugin_index":2}))
        );
        assert_eq!(
            Maolan::plugin_node_to_json(&PluginGraphNode::ClapPluginInstance(7), &id_to_index),
            Some(json!({"type":"clap_plugin","plugin_index":2}))
        );
    }

    #[test]
    fn zoom_slider_roundtrip_preserves_visible_bars() {
        for visible_bars in [0.25, 1.0, 2.0, 4.0, 16.0, 64.0, 256.0] {
            let slider = visible_bars_to_zoom_slider(visible_bars);
            let roundtrip = zoom_slider_to_visible_bars(slider);
            assert!((roundtrip - visible_bars).abs() < 0.001);
        }
    }

    #[test]
    fn zoom_slider_midpoint_is_geometric_midpoint() {
        let midpoint = zoom_slider_to_visible_bars(0.5);
        assert!((midpoint - 8.0).abs() < 0.001);
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_arrangement_zoom() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_zoom_session_{unique}"));

        let app = Maolan {
            ui: UiState {
                zoom_visible_bars: 6.5,
                ..Default::default()
            },
            ..Maolan::default()
        };
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let mut restored = Maolan {
            ui: UiState {
                zoom_visible_bars: 42.0,
                ..Default::default()
            },
            ..Maolan::default()
        };
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");

        assert!((restored.ui.zoom_visible_bars - 6.5).abs() < f32::EPSILON);

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_master_output_level() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_master_session_{unique}"));

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.hw_out_level = -7.5;
            state.hw_out_balance = 0.25;
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        assert_eq!(session["transport"]["hw_out_level"].as_f64(), Some(-7.5));
        assert_eq!(session["transport"]["hw_out_balance"].as_f64(), Some(0.25));

        let mut restored = Maolan::default();
        {
            let mut state = restored.state.write().expect("state lock poisoned");
            state.hw_out_level = 0.0;
            state.hw_out_balance = 0.0;
        }
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");

        {
            let state = restored.state.read().expect("state lock poisoned");
            assert!((state.hw_out_level - -7.5).abs() < f32::EPSILON);
            assert!((state.hw_out_balance - 0.25).abs() < f32::EPSILON);
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_track_positions() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_track_pos_session_{unique}"));

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tracks.push(crate::state::Track::new(
                "Drums".to_string(),
                0.0,
                2,
                2,
                0,
                0,
            ));
            if let Some(track) = state.tracks.iter_mut().find(|t| t.name == "Drums") {
                track.position = maolan_widgets::iced::Point::new(123.0, 456.0);
            }
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        let track = session["tracks"]
            .as_array()
            .expect("tracks array")
            .iter()
            .find(|t| t["name"].as_str() == Some("Drums"))
            .expect("Drums track");
        assert!((track["position"]["x"].as_f64().unwrap_or(0.0) - 123.0).abs() < f64::EPSILON);
        assert!((track["position"]["y"].as_f64().unwrap_or(0.0) - 456.0).abs() < f64::EPSILON);

        let mut restored = Maolan::default();
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            let pending = state
                .pending_track_positions
                .get("Drums")
                .copied()
                .expect("pending position for Drums");
            assert!((pending.x - 123.0).abs() < f32::EPSILON);
            assert!((pending.y - 456.0).abs() < f32::EPSILON);
        }

        let _ = restored.update(Message::Response(Ok(
            maolan_engine::message::Action::AddTrack {
                name: "Drums".to_string(),
                audio_ins: 2,
                audio_outs: 2,
                midi_ins: 0,
                midi_outs: 0,
                folder: false,
                mixosc_addr: None,
            },
        )));
        {
            let state = restored.state.read().expect("state lock poisoned");
            let track = state
                .tracks
                .iter()
                .find(|t| t.name == "Drums")
                .expect("Drums track after response");
            assert!((track.position.x - 123.0).abs() < f32::EPSILON);
            assert!((track.position.y - 456.0).abs() < f32::EPSILON);
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_musical_key() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root =
            std::env::temp_dir().join(format!("maolan_musical_key_session_{unique}"));

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.musical_key = crate::state::MusicalKey {
                root: crate::state::NoteName::FSharp,
                mode: crate::state::KeyMode::Minor,
            };
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        assert_eq!(
            session["transport"]["musical_key"].as_str(),
            Some("F# minor")
        );

        let mut restored = Maolan::default();
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            assert_eq!(
                state.musical_key,
                crate::state::MusicalKey {
                    root: crate::state::NoteName::FSharp,
                    mode: crate::state::KeyMode::Minor
                }
            );
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_song_scale_metadata() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_song_scale_session_{unique}"));

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.piano_scale_root = crate::message::PianoScaleRoot::FSharp;
            state.piano_scale = crate::message::PianoScale::HungarianMinor;
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        assert_eq!(session["metadata"]["scale_root"].as_str(), Some("F#"));
        assert_eq!(
            session["metadata"]["scale_mode"].as_str(),
            Some("Hungarian Minor")
        );

        let mut restored = Maolan::default();
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            assert_eq!(
                state.piano_scale_root,
                crate::message::PianoScaleRoot::FSharp
            );
            assert_eq!(
                state.piano_scale,
                crate::message::PianoScale::HungarianMinor
            );
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_load_without_musical_key_defaults_to_c_major() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_legacy_key_session_{unique}"));

        let app = Maolan::default();
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let mut session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        session["transport"]
            .as_object_mut()
            .expect("transport object")
            .remove("musical_key");
        let mut file = File::create(&session_path).expect("rewrite saved session");
        serde_json::to_writer_pretty(&mut file, &session).expect("write legacy session");

        let mut restored = Maolan::default();
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load legacy session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            assert_eq!(state.musical_key, crate::state::MusicalKey::default());
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[cfg(unix)]
    #[test]
    fn session_save_with_jack_writes_current_jack_routing() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_jack_save_{unique}"));
        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.selected_backend = crate::state::AudioBackendOption::Jack;
            state.jack_graph = test_jack_graph();
        }

        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session: serde_json::Value = serde_json::from_reader(
            File::open(session_root.join("main.json")).expect("open saved session"),
        )
        .expect("parse saved session");
        assert_eq!(
            session["jack_routing"]["connections"][0]["source"].as_str(),
            Some("system:capture_1")
        );
        assert_eq!(
            session["jack_routing"]["connections"][0]["destination"].as_str(),
            Some("maolan:in_1")
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[cfg(unix)]
    #[test]
    fn session_save_with_non_jack_preserves_loaded_jack_routing() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_jack_preserve_{unique}"));
        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            select_non_jack_backend(&mut state);
            state.jack_session_routing = Some(test_jack_graph());
            state.jack_graph = maolan_engine::message::JackGraphInfo::default();
        }

        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session: serde_json::Value = serde_json::from_reader(
            File::open(session_root.join("main.json")).expect("open saved session"),
        )
        .expect("parse saved session");
        assert_eq!(
            session["jack_routing"]["connections"][0]["source"].as_str(),
            Some("system:capture_1")
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[cfg(unix)]
    #[test]
    fn session_load_with_non_jack_keeps_but_ignores_jack_routing() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_jack_ignore_{unique}"));
        let app = Maolan::default();
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");
        let session_path = session_root.join("main.json");
        let mut session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open session"))
                .expect("parse session");
        session["jack_routing"] = serde_json::to_value(test_jack_graph()).unwrap();
        serde_json::to_writer_pretty(
            File::create(&session_path).expect("rewrite session"),
            &session,
        )
        .expect("write session");

        let mut restored = Maolan::default();
        {
            let mut state = restored.state.write().expect("state lock poisoned");
            select_non_jack_backend(&mut state);
        }
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        let state = restored.state.read().expect("state lock poisoned");
        assert_eq!(
            state
                .jack_session_routing
                .as_ref()
                .and_then(|routing| routing.connections.first())
                .map(|connection| connection.source.as_str()),
            Some("system:capture_1")
        );
        assert!(state.jack_graph.connections.is_empty());

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_restores_open_automation_lanes_without_growing_height() {
        use crate::message::{TrackAutomationMode, TrackAutomationTarget};
        use crate::state::{Track, TrackAutomationLane};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root =
            std::env::temp_dir().join(format!("maolan_track_automation_session_{unique}"));

        let saved_height = 200.0_f32;
        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state
                .tracks
                .push(Track::new("Drums".to_string(), 0.0, 2, 2, 0, 0));
            if let Some(track) = state.tracks.iter_mut().find(|t| t.name == "Drums") {
                track.height = saved_height;
                track.automation_mode = TrackAutomationMode::Touch;
                track.automation_lanes.push(TrackAutomationLane {
                    target: TrackAutomationTarget::Volume,
                    visible: true,
                    points: vec![],
                });
            }
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let mut restored = Maolan::default();
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            let (lanes, mode) = state
                .pending_track_automation
                .get("Drums")
                .expect("pending automation for Drums");
            assert_eq!(lanes.len(), 1);
            assert!(lanes[0].visible);
            assert_eq!(*mode, TrackAutomationMode::Touch);
        }

        let _ = restored.update(Message::Response(Ok(
            maolan_engine::message::Action::AddTrack {
                name: "Drums".to_string(),
                audio_ins: 2,
                audio_outs: 2,
                midi_ins: 0,
                midi_outs: 0,
                folder: false,
                mixosc_addr: None,
            },
        )));
        {
            let state = restored.state.read().expect("state lock poisoned");
            let track = state
                .tracks
                .iter()
                .find(|t| t.name == "Drums")
                .expect("Drums track after response");
            assert_eq!(track.automation_lane_count(), 1);
            assert!(track.automation_lanes[0].visible);
            assert_eq!(track.automation_mode, TrackAutomationMode::Touch);
            // Height must equal the saved combined height, not grow by a lane step.
            assert!((track.height - saved_height).abs() < f32::EPSILON);
            assert!(!state.pending_track_automation.contains_key("Drums"));
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_and_load_roundtrip_preserves_plugin_positions() {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_plugin_pos_session_{unique}"));

        let app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state
                .clap_plugins
                .push(maolan_engine::clap::ClapPluginInfo {
                    id: "test.plugin".to_string(),
                    name: "Test Plugin".to_string(),
                    path: "/fake/path/test.clap::test.plugin".to_string(),
                    capabilities: None,
                });
        }
        let track_name = "Synth".to_string();
        let plugin = PluginGraphPlugin {
            node: PluginGraphNode::ClapPluginInstance(0),
            instance_id: 0,
            format: "CLAP".to_string(),
            uri: "test.clap".to_string(),
            plugin_id: "test.plugin".to_string(),
            name: "Test Plugin".to_string(),
            main_audio_inputs: 2,
            main_audio_outputs: 2,
            audio_inputs: 2,
            audio_outputs: 2,
            midi_inputs: 0,
            midi_outputs: 0,
            state: None,
            bypassed: false,
        };
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state
                .plugin_graphs_by_track
                .insert(track_name.clone(), (vec![plugin.clone()], vec![]));
            state
                .plugin_graph_plugin_positions
                .entry(track_name.clone())
                .or_default()
                .insert(
                    plugin.instance_id,
                    maolan_widgets::iced::Point::new(242.0, 410.0),
                );
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        let pos = session["graphs"][&track_name]["plugin_positions"]["0"]
            .as_object()
            .expect("plugin position");
        assert!((pos["x"].as_f64().unwrap_or(0.0) - 242.0).abs() < f64::EPSILON);
        assert!((pos["y"].as_f64().unwrap_or(0.0) - 410.0).abs() < f64::EPSILON);

        let mut restored = Maolan::default();
        {
            let mut state = restored.state.write().expect("state lock poisoned");
            state
                .clap_plugins
                .push(maolan_engine::clap::ClapPluginInfo {
                    id: "test.plugin".to_string(),
                    name: "Test Plugin".to_string(),
                    path: "/fake/path/test.clap::test.plugin".to_string(),
                    capabilities: None,
                });
        }
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");
        {
            let state = restored.state.read().expect("state lock poisoned");
            let positions = state
                .plugin_graph_plugin_positions
                .get(&track_name)
                .expect("track plugin positions");
            let loaded = positions
                .get(&plugin.instance_id)
                .copied()
                .expect("plugin position");
            assert!((loaded.x - 242.0).abs() < f32::EPSILON);
            assert!((loaded.y - 410.0).abs() < f32::EPSILON);
        }

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_load_without_saved_arrangement_zoom_keeps_current_zoom() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root =
            std::env::temp_dir().join(format!("maolan_zoom_session_compat_{unique}"));

        let app = Maolan {
            ui: UiState {
                zoom_visible_bars: 5.0,
                ..Default::default()
            },
            ..Maolan::default()
        };
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let mut session: Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        session["ui"]
            .as_object_mut()
            .expect("ui object")
            .remove("zoom_visible_bars");
        serde_json::to_writer_pretty(
            File::create(&session_path).expect("rewrite session"),
            &session,
        )
        .expect("write compatibility session");

        let mut restored = Maolan {
            ui: UiState {
                zoom_visible_bars: 42.0,
                ..Default::default()
            },
            ..Maolan::default()
        };
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");

        assert!((restored.ui.zoom_visible_bars - 42.0).abs() < f32::EPSILON);

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_save_includes_per_track_midi_editor_view_mode() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root =
            std::env::temp_dir().join(format!("maolan_midi_view_mode_save_{unique}"));

        let app = Maolan {
            ..Maolan::default()
        };
        {
            let mut state = app.state.write().expect("state lock poisoned");
            let mut track = crate::state::Track::new("Drums".to_string(), 0.0, 2, 2, 1, 1);
            track.midi.editor_view_mode = crate::message::MidiEditorViewMode::DrumGrid;
            state.tracks.push(track);
        }
        app.save(session_root.to_string_lossy().to_string())
            .expect("save session");

        let session_path = session_root.join("main.json");
        let session: serde_json::Value =
            serde_json::from_reader(File::open(&session_path).expect("open saved session"))
                .expect("parse saved session");
        let tracks = session["tracks"].as_array().expect("tracks array");
        let drum_track = tracks
            .iter()
            .find(|t| t["name"] == "Drums")
            .expect("drums track");
        assert_eq!(
            drum_track["midi"]["editor_view_mode"],
            serde_json::json!("drumgrid")
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn session_load_populates_pending_track_midi_editor_view_mode() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root =
            std::env::temp_dir().join(format!("maolan_midi_view_mode_load_{unique}"));

        let session = serde_json::json!({
            "tracks": [{
                "name": "Drums",
                "level": 0.0,
                "balance": 0.0,
                "armed": false,
                "muted": false,
                "phase_inverted": false,
                "soloed": false,
                "input_monitor": false,
                "disk_monitor": true,
                "frozen": false,
                "height": 100.0,
                "audio": { "clips": [], "ins": 2, "outs": 2 },
                "midi": { "clips": [], "ins": 1, "outs": 1, "editor_view_mode": "drumgrid" },
                "position": { "x": 0.0, "y": 0.0 },
                "automation_mode": "read"
            }],
            "connections": [],
            "transport": {
                "loop_range_samples": null,
                "loop_enabled": false,
                "punch_range_samples": null,
                "punch_enabled": false,
                "sample_rate_hz": 48000,
                "tempo": 120.0,
                "time_signature_num": 4,
                "time_signature_denom": 4,
                "tempo_points": [{"sample": 0, "bpm": 120.0}],
                "time_signature_points": [{"sample": 0, "numerator": 4, "denominator": 4}]
            },
            "ui": {
                "tracks_width": 200.0,
                "mixer_height": 300.0,
                "zoom_visible_bars": 8.0,
                "snap_mode": "bar",
                "midi_snap_mode": "bar"
            },
            "export": {
                "sample_rate_hz": 48000,
                "format_wav": true,
                "format_flac": false,
                "format_mp3": false,
                "format_ogg": false,
                "bit_depth": "int24",
                "render_mode": "mixdown",
                "hw_out_ports": [],
                "realtime_fallback": false,
                "normalize": false,
                "normalize_mode": "peak",
                "normalize_dbfs_input": "-1.0",
                "normalize_lufs_input": "-14.0",
                "normalize_dbtp_input": "-1.0",
                "normalize_tp_limiter": false,
                "master_limiter": false,
                "master_limiter_ceiling_input": "-1.0"
            },
            "midi_learn_global": {
                "play_pause": null,
                "stop": null,
                "record_toggle": null
            }
        });

        fs::create_dir_all(&session_root).expect("create session dir");
        let session_path = session_root.join("main.json");
        serde_json::to_writer_pretty(
            File::create(&session_path).expect("create session file"),
            &session,
        )
        .expect("write session");

        let mut restored = Maolan {
            ..Maolan::default()
        };
        let _ = restored
            .load(session_root.to_string_lossy().to_string())
            .expect("load session");

        assert!(
            matches!(
                restored
                    .pending
                    .pending_track_midi_editor_view_mode
                    .get("Drums"),
                Some(crate::message::MidiEditorViewMode::DrumGrid)
            ),
            "expected DrumGrid in pending map, got {:?}",
            restored
                .pending
                .pending_track_midi_editor_view_mode
                .get("Drums")
        );

        let _ = restored.update(Message::Response(Ok(Action::AddTrack {
            name: "Drums".to_string(),
            audio_ins: 2,
            audio_outs: 2,
            midi_ins: 1,
            midi_outs: 1,
            folder: false,
            mixosc_addr: None,
        })));
        assert_eq!(
            restored.state.read().unwrap().tracks[0]
                .midi
                .editor_view_mode,
            crate::message::MidiEditorViewMode::DrumGrid
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn undo_track_removal_restores_midi_editor_view_mode() {
        let mut app = Maolan::default();
        let mut track = crate::state::Track::new("Drums".into(), 0.0, 0, 2, 1, 0);
        track.midi.editor_view_mode = crate::message::MidiEditorViewMode::DrumGrid;
        app.state.write().unwrap().tracks.push(track);

        let _ = app.update(Message::Response(Ok(Action::RemoveTrack("Drums".into()))));
        let _ = app.update(Message::Response(Ok(Action::AddTrack {
            name: "Drums".into(),
            audio_ins: 0,
            audio_outs: 2,
            midi_ins: 1,
            midi_outs: 0,
            folder: false,
            mixosc_addr: None,
        })));

        let state = app.state.read().unwrap();
        let track = state
            .tracks
            .iter()
            .find(|track| track.name == "Drums")
            .unwrap();
        assert_eq!(
            track.midi.editor_view_mode,
            crate::message::MidiEditorViewMode::DrumGrid
        );
    }

    #[test]
    fn cleanup_targets_include_pitchmap_sidecars_only() {
        assert!(Maolan::is_cleanup_target_rel("audio/clip_pitchmap.txt"));
        assert!(Maolan::is_cleanup_target_rel("audio/clip_pitchmap_001.txt"));
        assert!(Maolan::is_cleanup_target_rel("audio/song.wav"));
        assert!(Maolan::is_cleanup_target_rel("midi/pattern.midi"));
        assert!(!Maolan::is_cleanup_target_rel("audio/notes.txt"));
        assert!(!Maolan::is_cleanup_target_rel("audio/../notes.txt"));
        assert!(Maolan::is_cleanup_target_rel("peaks/cache.json.meta"));
        assert!(!Maolan::is_cleanup_target_rel("pitch/cache.txt"));
    }

    #[test]
    fn normalize_session_media_rel_rejects_unsafe_paths_and_normalizes_current_dir() {
        assert_eq!(
            Maolan::normalize_session_media_rel("./audio/clip.wav").as_deref(),
            Some("audio/clip.wav")
        );
        assert_eq!(
            Maolan::normalize_session_media_rel("peaks/clip.json").as_deref(),
            Some("peaks/clip.json")
        );
        assert!(Maolan::normalize_session_media_rel("/tmp/clip.wav").is_none());
        assert!(Maolan::normalize_session_media_rel("../audio/clip.wav").is_none());
    }

    #[test]
    fn file_extension_lower_normalizes_case_and_trims_dot() {
        assert_eq!(
            Maolan::file_extension_lower(std::path::Path::new("Song.MP3")).as_deref(),
            Some("mp3")
        );
        assert_eq!(
            Maolan::file_extension_lower(std::path::Path::new("clip..WAV")).as_deref(),
            Some("wav")
        );
        assert!(Maolan::file_extension_lower(std::path::Path::new("no_extension")).is_none());
    }

    #[test]
    fn import_path_helpers_accept_case_insensitive_extensions() {
        assert!(Maolan::is_import_audio_path(std::path::Path::new(
            "take.FLAC"
        )));
        assert!(Maolan::is_import_audio_path(std::path::Path::new(
            "take.WAV"
        )));
        assert!(Maolan::is_import_audio_path(std::path::Path::new(
            "take.MP3"
        )));
        assert!(Maolan::is_import_audio_path(std::path::Path::new(
            "take.OGG"
        )));
        assert!(Maolan::is_import_midi_path(std::path::Path::new(
            "pattern.MID"
        )));
        assert!(Maolan::is_import_midi_path(std::path::Path::new(
            "pattern.Midi"
        )));
        assert!(!Maolan::is_import_audio_path(std::path::Path::new(
            "take.txt"
        )));
        assert!(!Maolan::is_import_midi_path(std::path::Path::new(
            "pattern.txt"
        )));
    }

    #[test]
    fn import_track_base_name_trims_and_sanitizes_file_stem() {
        assert_eq!(
            Maolan::import_track_base_name(std::path::Path::new("  Lead Vox!!.wav  ")),
            "Lead_Vox__"
        );
        assert_eq!(
            Maolan::import_track_base_name(std::path::Path::new("   .wav")),
            "clip"
        );
    }

    #[test]
    fn unique_track_name_uses_first_available_numeric_suffix() {
        let mut used = HashSet::from([
            "Track".to_string(),
            "Track_2".to_string(),
            "Track_3".to_string(),
        ]);

        let unique = Maolan::unique_track_name("Track", &mut used);

        assert_eq!(unique, "Track_4");
        assert!(used.contains("Track_4"));
    }

    #[test]
    fn unique_import_rel_path_appends_numeric_suffix_when_name_exists() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_import_{unique}"));
        fs::create_dir_all(session_root.join("audio")).expect("create temp audio dir");
        fs::write(session_root.join("audio/clip.wav"), b"").expect("seed existing import");

        let rel = Maolan::unique_import_rel_path(&session_root, "audio", "clip", "wav").unwrap();

        assert_eq!(rel, "audio/clip_001.wav");

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn referenced_session_media_paths_include_indirect_and_frozen_assets() {
        let mut state = crate::state::StateData::default();
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 1, 1);
        let lead_pitch_cache =
            Maolan::pitch_correction_cache_rel("audio/lead_src.wav", 0, 0, Default::default());
        let frozen_pitch_cache =
            Maolan::pitch_correction_cache_rel("audio/frozen_src.wav", 0, 0, Default::default());
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio/lead.wav".to_string(),
            pitch_correction_source_name: Some("audio/lead_src.wav".to_string()),
            peaks_file: Some("peaks/lead.json".to_string()),
            ..Default::default()
        });
        track.audio.clips.push(crate::state::AudioClip {
            name: "/tmp/external.wav".to_string(),
            ..Default::default()
        });
        track.midi.clips.push(crate::state::MIDIClip {
            name: "midi/pattern.mid".to_string(),
            ..Default::default()
        });
        track.frozen_audio_backup.push(crate::state::AudioClip {
            name: "audio/frozen.wav".to_string(),
            pitch_correction_source_name: Some("audio/frozen_src.wav".to_string()),
            peaks_file: Some("peaks/frozen.json".to_string()),
            ..Default::default()
        });
        track.frozen_midi_backup.push(crate::state::MIDIClip {
            name: "midi/ghost.midi".to_string(),
            ..Default::default()
        });
        track.frozen_render_clip = Some("audio/render.wav".to_string());
        state.tracks.push(track);

        let referenced = Maolan::referenced_session_media_paths(&state);

        assert!(referenced.contains("audio/lead.wav"));
        assert!(referenced.contains("audio/lead_src.wav"));
        assert!(referenced.contains("peaks/lead.json"));
        assert!(referenced.contains("peaks/lead.json.meta"));
        assert!(referenced.contains(&lead_pitch_cache));
        assert!(referenced.contains("midi/pattern.mid"));
        assert!(referenced.contains("audio/frozen.wav"));
        assert!(referenced.contains("audio/frozen_src.wav"));
        assert!(referenced.contains("peaks/frozen.json"));
        assert!(referenced.contains("peaks/frozen.json.meta"));
        assert!(referenced.contains(&frozen_pitch_cache));
        assert!(referenced.contains("midi/ghost.midi"));
        assert!(referenced.contains("audio/render.wav"));
        assert!(!referenced.contains("/tmp/external.wav"));
    }

    #[test]
    fn referenced_session_media_paths_use_source_offset_and_length_for_pitch_cache_keys() {
        let mut state = crate::state::StateData::default();
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 1, 1);
        let expected_cache =
            Maolan::pitch_correction_cache_rel("audio/source.wav", 128, 4096, Default::default());
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio/rendered.wav".to_string(),
            offset: 12,
            length: 64,
            pitch_correction_source_name: Some("audio/source.wav".to_string()),
            pitch_correction_source_offset: Some(128),
            pitch_correction_source_length: Some(4096),
            ..Default::default()
        });
        state.tracks.push(track);

        let referenced = Maolan::referenced_session_media_paths(&state);

        assert!(referenced.contains("audio/rendered.wav"));
        assert!(referenced.contains("audio/source.wav"));
        assert!(referenced.contains(&expected_cache));
    }

    #[test]
    fn delete_unused_session_media_files_keeps_clip_referenced_by_other_branch() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_cleanup_{unique}"));
        fs::create_dir_all(session_root.join("audio")).expect("create temp audio dir");
        fs::write(session_root.join("audio/keep.wav"), b"x").expect("seed media");

        let mut data = crate::state::StateData::default();
        data.unused_audio_clips.push(crate::state::AudioClip {
            id: "clip-1".to_string(),
            name: "audio/keep.wav".to_string(),
            ..Default::default()
        });
        let state: crate::state::State = std::sync::Arc::new(std::sync::RwLock::new(data));

        let mut other_track = crate::state::Track::new("Other".to_string(), 0.0, 1, 1, 1, 1);
        other_track.audio.clips.push(crate::state::AudioClip {
            name: "audio/keep.wav".to_string(),
            ..Default::default()
        });
        let other_branch = serde_json::json!({
            "tracks": serde_json::to_value(vec![&other_track]).expect("serialize track"),
        });
        fs::write(
            session_root.join("other.json"),
            serde_json::to_string(&other_branch).expect("serialize branch"),
        )
        .expect("write other branch");

        let report = Maolan::delete_unused_session_media_files_for(&state, "main", &session_root)
            .expect("cleanup");

        assert!(report.deleted_clips.is_empty());
        assert!(report.deleted_files.is_empty());
        assert!(session_root.join("audio/keep.wav").exists());
        assert_eq!(
            state
                .read()
                .expect("state lock poisoned")
                .unused_audio_clips
                .len(),
            1
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn delete_unused_session_media_files_keeps_clip_referenced_by_other_branch_session_slot() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_cleanup_slot_{unique}"));
        fs::create_dir_all(session_root.join("audio")).expect("create temp audio dir");
        fs::write(session_root.join("audio/keep.wav"), b"x").expect("seed media");

        let mut data = crate::state::StateData::default();
        data.unused_audio_clips.push(crate::state::AudioClip {
            id: "clip-1".to_string(),
            name: "audio/keep.wav".to_string(),
            ..Default::default()
        });
        let state: crate::state::State = std::sync::Arc::new(std::sync::RwLock::new(data));

        let mut matrix = crate::state::SessionMatrix::default();
        matrix.ensure_track_slots("Track");
        matrix.slot_mut("Track", 0).unwrap().clip = Some(crate::state::SlotClipRef {
            clip_id: "clip-1".to_string(),
            groove: None,
            launch_mode: crate::state::LaunchMode::Toggle,
            launch_quantization: crate::state::LaunchQuantization::Bar,
            loop_enabled: true,
            loop_start_samples: 0,
            loop_end_samples: 0,
        });
        let other_branch = serde_json::json!({
            "unused_audio_clips": serde_json::to_value(vec![crate::state::AudioClip {
                id: "clip-1".to_string(),
                name: "audio/keep.wav".to_string(),
                ..Default::default()
            }])
            .expect("serialize clip"),
            "session_matrix": serde_json::to_value(matrix).expect("serialize matrix"),
        });
        fs::write(
            session_root.join("other.json"),
            serde_json::to_string(&other_branch).expect("serialize branch"),
        )
        .expect("write other branch");

        let report = Maolan::delete_unused_session_media_files_for(&state, "main", &session_root)
            .expect("cleanup");

        assert!(report.deleted_clips.is_empty());
        assert!(report.deleted_files.is_empty());
        assert!(session_root.join("audio/keep.wav").exists());
        assert_eq!(
            state
                .read()
                .expect("state lock poisoned")
                .unused_audio_clips
                .len(),
            1
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn delete_unused_session_media_files_removes_unreferenced_clip_and_media() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_cleanup_{unique}"));
        fs::create_dir_all(session_root.join("audio")).expect("create temp audio dir");
        fs::write(session_root.join("audio/gone.wav"), b"x").expect("seed media");

        let mut data = crate::state::StateData::default();
        data.unused_audio_clips.push(crate::state::AudioClip {
            id: "clip-2".to_string(),
            name: "audio/gone.wav".to_string(),
            ..Default::default()
        });
        let state: crate::state::State = std::sync::Arc::new(std::sync::RwLock::new(data));

        let report = Maolan::delete_unused_session_media_files_for(&state, "main", &session_root)
            .expect("cleanup");

        assert_eq!(report.deleted_clips, vec!["clip-2".to_string()]);
        assert!(report.deleted_files.iter().any(|i| i == "audio/gone.wav"));
        assert!(!session_root.join("audio/gone.wav").exists());
        assert!(
            state
                .read()
                .expect("state lock poisoned")
                .unused_audio_clips
                .is_empty()
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn insert_referenced_session_media_path_ignores_unsafe_inputs() {
        let mut referenced = HashSet::new();

        Maolan::insert_referenced_session_media_path(&mut referenced, "/tmp/external.wav");
        Maolan::insert_referenced_session_media_path(&mut referenced, "../audio/clip.wav");
        Maolan::insert_referenced_session_media_path(&mut referenced, "audio/clip.wav");

        assert_eq!(referenced, HashSet::from(["audio/clip.wav".to_string()]));
    }

    #[test]
    fn pitch_correction_cache_rel_is_stable_and_changes_with_segment_and_detector() {
        let classic = maolan_engine::message::PitchCorrectionDetector::Classic;
        let neural = maolan_engine::message::PitchCorrectionDetector::Neural;
        let a = Maolan::pitch_correction_cache_rel("audio/source.wav", 0, 1024, classic);
        let b = Maolan::pitch_correction_cache_rel("audio/source.wav", 0, 1024, classic);
        let c = Maolan::pitch_correction_cache_rel("audio/source.wav", 1, 1024, classic);
        let d = Maolan::pitch_correction_cache_rel("audio/source.wav", 0, 2048, classic);
        let e = Maolan::pitch_correction_cache_rel("audio/source.wav", 0, 1024, neural);

        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
        assert_ne!(a, e);
    }

    #[test]
    fn collect_cleanup_candidate_files_recurses_and_skips_referenced_media() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_cleanup_{unique}"));
        fs::create_dir_all(session_root.join("audio/nested")).expect("create nested audio dir");
        fs::create_dir_all(session_root.join("peaks")).expect("create peaks dir");
        fs::create_dir_all(session_root.join("pitch")).expect("create pitch dir");

        fs::write(session_root.join("audio/keep.wav"), b"").expect("write keep file");
        fs::write(session_root.join("audio/nested/drop_pitchmap.txt"), b"")
            .expect("write nested pitchmap");
        fs::write(session_root.join("peaks/drop.json"), b"").expect("write peak file");
        fs::write(session_root.join("pitch/drop.json"), b"").expect("write pitch cache");
        fs::write(session_root.join("audio/ignore.txt"), b"").expect("write ignored text");

        let referenced = HashSet::from(["audio/keep.wav".to_string()]);
        let mut out = Vec::new();
        Maolan::collect_cleanup_candidate_files(
            &session_root.join("audio"),
            &session_root,
            &referenced,
            &mut out,
        )
        .expect("scan audio");
        Maolan::collect_cleanup_candidate_files(
            &session_root.join("peaks"),
            &session_root,
            &referenced,
            &mut out,
        )
        .expect("scan peaks");
        Maolan::collect_cleanup_candidate_files(
            &session_root.join("pitch"),
            &session_root,
            &referenced,
            &mut out,
        )
        .expect("scan pitch");
        out.sort_by(|a, b| a.1.cmp(&b.1));

        let rels: Vec<_> = out.into_iter().map(|(_, rel)| rel).collect();
        assert_eq!(
            rels,
            vec![
                "audio/nested/drop_pitchmap.txt".to_string(),
                "peaks/drop.json".to_string(),
                "pitch/drop.json".to_string(),
            ]
        );

        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn delete_unused_session_media_files_cleans_data_and_keeps_plugin_assets() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_test_cleanup_data_{unique}"));
        fs::create_dir_all(session_root.join("data")).expect("create data directory");
        for name in ["current.nam", "other_branch.wav", "stale.nam"] {
            fs::write(session_root.join("data").join(name), b"asset").expect("seed asset");
        }

        let current_bytes = b"maolan-modeler-state-v0.3.0\n{\"NAMPath\":\"data/current.nam\"}";
        let mut current_track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 1, 1);
        current_track.audio.clips.push(crate::state::AudioClip {
            plugin_graph_json: Some(serde_json::json!({
                "plugins": [{"state": {"bytes": current_bytes.to_vec()}}]
            })),
            ..Default::default()
        });
        let mut data = crate::state::StateData::default();
        data.tracks.push(current_track);
        let state: crate::state::State = std::sync::Arc::new(std::sync::RwLock::new(data));

        let other_branch = serde_json::json!({
            "graphs": {
                "Track": {"plugins": [{"state": {"IRPath": "data/other_branch.wav"}}]}
            }
        });
        fs::write(
            session_root.join("other.json"),
            serde_json::to_string(&other_branch).expect("serialize branch"),
        )
        .expect("write other branch");

        let report = Maolan::delete_unused_session_media_files_for(&state, "main", &session_root)
            .expect("cleanup");

        assert_eq!(report.deleted_files, vec!["data/stale.nam"]);
        assert!(session_root.join("data/current.nam").exists());
        assert!(session_root.join("data/other_branch.wav").exists());
        assert!(!session_root.join("data/stale.nam").exists());
        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn export_range_selection_updates_selected_range() {
        let mut app = Maolan::default();
        for range in [
            ExportRange::Loop,
            ExportRange::Punch,
            ExportRange::All,
            ExportRange::Session,
        ] {
            let _ = app.update(Message::ExportRangeSelected(range));
            assert_eq!(app.transfer.export_range, range);
        }
    }

    #[test]
    fn import_prepared_audio_peaks_stores_precomputed_peaks_by_clip_key() {
        let mut app = Maolan::default();
        let peaks = Arc::new(vec![vec![[0.1_f32, 0.4_f32], [-0.2_f32, 0.3_f32]]]);

        let _ = app.update(Message::ImportPreparedAudioPeaks {
            track_name: "Track".to_string(),
            clip_name: "audio/import.wav".to_string(),
            start: 0,
            length: 256,
            offset: 0,
            peaks: peaks.clone(),
        });

        let key = Maolan::audio_clip_key("Track", "audio/import.wav", 0, 256, 0);
        assert_eq!(
            app.pending.pending_precomputed_peaks.get(&key),
            Some(&peaks)
        );
    }

    #[test]
    fn add_clip_response_generates_missing_mp3_peaks() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock audio peak test");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_open_mp3_peaks_{unique}"));
        fs::create_dir_all(session_root.join("audio")).expect("create audio directory");
        let source_path = session_root.join("audio/clip.mp3");
        maolan_engine::audio_codec::encode_audio_to_file(
            &source_path,
            &[0.1; 2048],
            1,
            48_000,
            maolan_engine::audio_codec::AudioEncodeFormat::Mp3,
            maolan_engine::audio_codec::AudioDither::None,
        )
        .expect("write test MP3");
        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.clear();
        }

        let mut app = Maolan {
            session_dir: Some(session_root.clone()),
            ..Default::default()
        };
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Track".to_string(),
                0.0,
                1,
                1,
                0,
                0,
            ));
        let _ = app.update(Message::Response(Ok(Action::AddClip {
            clip_id: "mp3-clip".to_string(),
            name: "audio/clip.mp3".to_string(),
            track_name: "Track".to_string(),
            start: 0,
            length: 2048,
            offset: 0,
            input_channel: 0,
            muted: false,
            reversed: false,
            groove: None,
            gain_db: 0.0,
            peaks_file: None,
            kind: Kind::Audio,
            fade_enabled: false,
            fade_in_samples: 0,
            fade_out_samples: 0,
            source_name: None,
            source_offset: None,
            source_length: None,
            preview_name: None,
            pitch_correction_points: Vec::new(),
            pitch_correction_frame_likeness: None,
            pitch_correction_inertia_ms: None,
            pitch_correction_formant_compensation: None,
            pitch_correction_detector: Default::default(),
            pitch_correction_mode: Default::default(),
            plugin_graph_json: None,
        })));

        let key = Maolan::audio_clip_key("Track", "audio/clip.mp3", 0, 2048, 0);
        assert!(app.pending.pending_peak_rebuilds.contains(&key));
        for _ in 0..100 {
            let _ = app.update(Message::DrainAudioPeakUpdates);
            if !app.pending.pending_peak_rebuilds.contains(&key) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        assert!(!app.pending.pending_peak_rebuilds.contains(&key));
        let state = app.state.read().expect("state lock poisoned");
        assert!(!state.tracks[0].audio.clips[0].peaks.is_empty());
        drop(state);
        fs::remove_dir_all(&session_root).expect("cleanup temp session");
    }

    #[test]
    fn drain_audio_peak_updates_applies_chunks_and_clears_pending_rebuilds() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock audio peak test");
        let mut app = Maolan::default();
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio/import.wav".to_string(),
            start: 0,
            length: 256,
            offset: 0,
            peaks: Arc::new(Vec::new()),
            ..Default::default()
        });
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(track);

        let key = Maolan::audio_clip_key("Track", "audio/import.wav", 0, 256, 0);
        app.pending.pending_peak_rebuilds.insert(key.clone());

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.clear();
            queue.push(AudioPeakChunkUpdate {
                track_name: "Track".to_string(),
                clip_name: "audio/import.wav".to_string(),
                start: 0,
                length: 256,
                offset: 0,
                channels: 1,
                target_bins: 4,
                bin_start: 0,
                peaks: vec![vec![
                    [-0.8_f32, 0.1_f32],
                    [-0.4_f32, 0.3_f32],
                    [-0.2_f32, 0.6_f32],
                    [-0.1_f32, 0.9_f32],
                ]],
                done: false,
            });
            queue.push(AudioPeakChunkUpdate {
                track_name: "Track".to_string(),
                clip_name: "audio/import.wav".to_string(),
                start: 0,
                length: 256,
                offset: 0,
                channels: 1,
                target_bins: 4,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }

        let _ = app.update(Message::DrainAudioPeakUpdates);

        let state = app.state.read().expect("state lock poisoned");
        let clip = &state.tracks[0].audio.clips[0];
        assert_eq!(clip.peaks.len(), 1);
        assert_eq!(clip.peaks[0].len(), 4);
        assert_eq!(clip.peaks[0][0], [-0.8_f32, 0.1_f32]);
        assert_eq!(clip.peaks[0][3], [-0.1_f32, 0.9_f32]);
        drop(state);

        assert!(!app.pending.pending_peak_rebuilds.contains(&key));
    }

    #[test]
    fn drain_audio_peak_updates_accumulates_multiple_chunks() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock audio peak test");
        let mut app = Maolan::default();
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 1, 0, 0);
        track.audio.clips.push(crate::state::AudioClip {
            name: "audio/import.wav".to_string(),
            start: 0,
            length: 256,
            offset: 0,
            peaks: Arc::new(Vec::new()),
            ..Default::default()
        });
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(track);

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.clear();
            queue.push(AudioPeakChunkUpdate {
                track_name: "Track".to_string(),
                clip_name: "audio/import.wav".to_string(),
                start: 0,
                length: 256,
                offset: 0,
                channels: 1,
                target_bins: 4,
                bin_start: 0,
                peaks: vec![vec![[-0.8_f32, 0.1_f32], [-0.4_f32, 0.3_f32]]],
                done: false,
            });
        }
        let _ = app.update(Message::DrainAudioPeakUpdates);

        if let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock() {
            queue.push(AudioPeakChunkUpdate {
                track_name: "Track".to_string(),
                clip_name: "audio/import.wav".to_string(),
                start: 0,
                length: 256,
                offset: 0,
                channels: 1,
                target_bins: 4,
                bin_start: 2,
                peaks: vec![vec![[-0.2_f32, 0.6_f32], [-0.1_f32, 0.9_f32]]],
                done: false,
            });
            queue.push(AudioPeakChunkUpdate {
                track_name: "Track".to_string(),
                clip_name: "audio/import.wav".to_string(),
                start: 0,
                length: 256,
                offset: 0,
                channels: 1,
                target_bins: 4,
                bin_start: 0,
                peaks: Vec::new(),
                done: true,
            });
        }
        let _ = app.update(Message::DrainAudioPeakUpdates);

        let state = app.state.read().expect("state lock poisoned");
        let clip = &state.tracks[0].audio.clips[0];
        assert_eq!(
            clip.peaks.as_ref(),
            &vec![vec![
                [-0.8_f32, 0.1_f32],
                [-0.4_f32, 0.3_f32],
                [-0.2_f32, 0.6_f32],
                [-0.1_f32, 0.9_f32],
            ]]
        );
    }

    #[test]
    fn import_progress_only_finishes_on_last_file_at_full_progress() {
        let mut app = Maolan {
            transfer: TransferState {
                import_in_progress: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::ImportProgress {
            file_index: 1,
            total_files: 2,
            file_progress: 1.0,
            filename: "first.wav".to_string(),
            operation: None,
        });
        assert!(app.transfer.import_in_progress);

        let _ = app.update(Message::ImportProgress {
            file_index: 2,
            total_files: 2,
            file_progress: 0.5,
            filename: "second.wav".to_string(),
            operation: Some("Decoding".to_string()),
        });
        assert!(app.transfer.import_in_progress);

        let _ = app.update(Message::ImportProgress {
            file_index: 2,
            total_files: 2,
            file_progress: 1.0,
            filename: "second.wav".to_string(),
            operation: None,
        });
        assert!(!app.transfer.import_in_progress);
    }

    #[cfg(unix)]
    #[test]
    fn clip_plugin_snapshot_preserves_existing_vst3_state_blob() {
        let previous = json!({
            "plugins": [{
                "format": "VST3",
                "uri": "/tmp/test.vst3",
                "state": {"bytes": [1, 2, 3]}
            }],
            "connections": []
        });
        let plugins = vec![maolan_engine::message::PluginGraphPlugin {
            node: maolan_engine::message::PluginGraphNode::Vst3PluginInstance(0),
            instance_id: 0,
            format: "VST3".to_string(),
            uri: "/tmp/test.vst3".to_string(),
            plugin_id: "plugin-id".to_string(),
            name: "Test".to_string(),
            main_audio_inputs: 2,
            main_audio_outputs: 2,
            audio_inputs: 2,
            audio_outputs: 2,
            midi_inputs: 0,
            midi_outputs: 0,
            state: None,
            bypassed: false,
        }];

        let snapshot = Maolan::plugin_graph_snapshot_to_json(Some(&previous), &plugins, &[]);
        assert_eq!(snapshot["plugins"][0]["state"], json!({"bytes": [1, 2, 3]}));
    }

    #[cfg(unix)]
    #[test]
    fn plugin_graph_saved_state_from_json_reads_plugin_slot_by_index() {
        let graph = json!({
            "plugins": [
                {
                    "format": "VST3",
                    "uri": "/plugins/one.vst3",
                    "state": {
                        "plugin_id": "one",
                        "component_state": [1, 2],
                        "controller_state": [3]
                    }
                },
                {
                    "format": "VST3",
                    "uri": "/plugins/two.vst3",
                    "state": {
                        "plugin_id": "two",
                        "component_state": [9],
                        "controller_state": []
                    }
                }
            ],
            "connections": []
        });

        let state = Maolan::plugin_graph_saved_state_from_json::<
            maolan_engine::vst3::Vst3PluginState,
        >(Some(&graph), 1)
        .expect("saved state");

        assert_eq!(state.plugin_id, "two");
        assert_eq!(state.component_state, vec![9]);
        assert!(state.controller_state.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn plugin_graph_json_with_saved_plugin_state_updates_only_target_plugin() {
        let graph = json!({
            "plugins": [
                {
                    "format": "VST3",
                    "uri": "/plugins/one.vst3",
                    "state": {
                        "plugin_id": "one",
                        "component_state": [1],
                        "controller_state": []
                    }
                },
                {
                    "format": "VST3",
                    "uri": "/plugins/two.vst3",
                    "state": {
                        "plugin_id": "two",
                        "component_state": [2],
                        "controller_state": []
                    }
                }
            ],
            "connections": []
        });

        let updated = Maolan::plugin_graph_json_with_saved_plugin_state(
            Some(&graph),
            1,
            json!({
                "plugin_id": "two",
                "component_state": [7, 8],
                "controller_state": [6]
            }),
        )
        .expect("updated graph");

        assert_eq!(
            updated["plugins"][0]["state"]["component_state"],
            json!([1])
        );
        assert_eq!(
            updated["plugins"][1]["state"]["component_state"],
            json!([7, 8])
        );
        assert_eq!(
            updated["plugins"][1]["state"]["controller_state"],
            json!([6])
        );
    }

    #[test]
    fn core_toggle_transport_requires_loaded_hw() {
        let mut app = Maolan::default();
        app.state.write().expect("state lock poisoned").hw_loaded = false;

        let _ = app.update(Message::ToggleTransport);

        assert!(!app.transport.playing);
        assert!(!app.transport.paused);
    }

    #[test]
    fn core_toggle_transport_stops_active_playback_and_clears_preview() {
        let mut app = Maolan {
            transport: TransportUiState {
                playing: true,
                paused: false,
                ..Default::default()
            },
            rec: RecordingPreviewState {
                recording_preview_start_sample: Some(12),
                recording_preview_sample: Some(24),
                ..Default::default()
            },
            ..Maolan::default()
        };
        app.state.write().expect("state lock poisoned").hw_loaded = true;
        app.automation
            .track_automation_runtime
            .insert("Track".to_string(), TrackAutomationRuntime::default());
        app.automation
            .touch_automation_overrides
            .insert("Track".to_string(), HashMap::new());
        app.automation
            .touch_active_keys
            .insert("Track".to_string(), HashSet::new());
        app.automation
            .latch_automation_overrides
            .insert("Track".to_string(), HashMap::new());

        let _ = app.update(Message::ToggleTransport);

        assert!(!app.transport.playing);
        assert!(!app.transport.paused);
        assert!(app.rec.recording_preview_start_sample.is_none());
        assert!(app.automation.track_automation_runtime.is_empty());
        assert!(app.automation.touch_automation_overrides.is_empty());
        assert!(app.automation.touch_active_keys.is_empty());
        assert!(app.automation.latch_automation_overrides.is_empty());
    }

    #[test]
    fn toggle_transport_stop_after_recording_disarms_record_toggle() {
        let mut app = Maolan {
            transport: TransportUiState {
                record_armed: true,
                playing: true,
                ..Default::default()
            },
            ..Maolan::default()
        };
        app.state.write().expect("state lock poisoned").hw_loaded = true;

        let _ = app.update(Message::ToggleTransport);

        assert!(!app.transport.playing);
        assert!(
            !app.transport.record_armed,
            "the Space play/stop toggle disarms after a recording, like the stop button"
        );
    }

    #[test]
    fn core_toggle_transport_starts_preview_when_record_armed() {
        let mut app = Maolan {
            transport: TransportUiState {
                record_armed: true,
                transport_samples: 128.0,
                ..Default::default()
            },
            ..Maolan::default()
        };
        app.state.write().expect("state lock poisoned").hw_loaded = true;

        let _ = app.update(Message::ToggleTransport);

        assert!(app.transport.playing);
        assert!(!app.transport.paused);
        assert_eq!(app.rec.recording_preview_start_sample, Some(128));
        assert_eq!(app.rec.recording_preview_sample, Some(128));
    }

    #[test]
    fn session_restore_blocks_play_until_engine_acknowledges_completion() {
        let mut app = Maolan::default();
        app.state.write().expect("state lock poisoned").hw_loaded = true;
        app.session_ops.session_restore_in_progress = true;
        for message in [
            Message::TransportPlay,
            Message::ToggleTransport,
            Message::TransportPause,
        ] {
            let _ = app.update(message);
            assert!(!app.transport.playing);
            assert!(!app.transport.live_session_playing);
        }
        let _ = app.update(Message::SessionRestoreSendFinished(Ok(())));
        assert!(app.session_ops.session_restore_in_progress);
        let _ = app.update(Message::Response(Ok(Action::EndSessionRestore)));
        assert!(!app.session_ops.session_restore_in_progress);
        let _ = app.update(Message::TransportPlay);
        assert!(app.transport.playing);
    }

    #[test]
    fn session_restore_preserves_saved_track_order_across_reloads() {
        let mut app = Maolan::default();
        let saved_order = ["Drums", "Bass", "Vocals"];
        for _ in 0..3 {
            let _ = app.update(Message::Response(Ok(Action::BeginSessionRestore)));
            for name in saved_order {
                let _ = app.update(Message::Response(Ok(Action::RemoveTrack(name.into()))));
            }
            for name in saved_order {
                let _ = app.update(Message::Response(Ok(Action::AddTrack {
                    name: name.into(),
                    audio_ins: 1,
                    audio_outs: 1,
                    midi_ins: 0,
                    midi_outs: 0,
                    folder: false,
                    mixosc_addr: None,
                })));
            }
            let _ = app.update(Message::Response(Ok(Action::EndSessionRestore)));
            let state = app.state.read().expect("state lock poisoned");
            assert_eq!(
                state
                    .tracks
                    .iter()
                    .map(|track| track.name.as_str())
                    .collect::<Vec<_>>(),
                saved_order
            );
            assert!(state.undo_track_indices.is_empty());
        }
    }

    #[test]
    fn session_restore_send_failure_leaves_loading_view() {
        let mut app = Maolan::default();
        app.session_ops.session_restore_in_progress = true;
        let _ = app.update(Message::SessionRestoreSendFinished(Err(
            "disconnected".into()
        )));
        assert!(!app.session_ops.session_restore_in_progress);
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .message
                .contains("disconnected")
        );
    }

    #[test]
    fn transport_play_in_session_view_starts_even_when_scene_is_empty() {
        let mut app = Maolan::default();
        app.state.write().expect("state lock poisoned").view = crate::state::View::Session;

        let _ = app.update(Message::TransportPlay);

        assert!(app.transport.live_session_playing);
    }

    #[test]
    fn session_scene_pressed_selects_scene_while_live_playing() {
        let mut app = Maolan {
            transport: TransportUiState {
                live_session_playing: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::SessionScenePressed(0));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .selected_scene,
            Some(0)
        );

        // Pressing the selected scene again keeps the selection (the engine
        // re-triggers it at the end of the current pass).
        let _ = app.update(Message::SessionScenePressed(0));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .selected_scene,
            Some(0)
        );
    }

    #[test]
    fn session_scene_pressed_while_stopped_selects_scene() {
        let mut app = Maolan::default();
        // The default session has one scene; add a second so index 1 exists.
        app.state
            .write()
            .expect("state lock poisoned")
            .session
            .add_scene();

        let _ = app.update(Message::SessionScenePressed(1));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .selected_scene,
            Some(1)
        );

        let _ = app.update(Message::SessionScenePressed(0));
        assert_eq!(
            app.state
                .read()
                .expect("state lock poisoned")
                .selected_scene,
            Some(0)
        );
    }

    #[test]
    fn transport_play_in_session_view_starts_selected_scene() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.view = crate::state::View::Session;
            state.session.add_scene();
            state.tracks.push(crate::state::Track::new(
                "Track 1".to_string(),
                0.0,
                2,
                2,
                0,
                0,
            ));
            state.session.ensure_track_slots("Track 1");
            let slot = state
                .session
                .slot_mut("Track 1", 1)
                .expect("scene 1 slot exists");
            slot.clip = Some(crate::state::SlotClipRef {
                clip_id: "clip-1".to_string(),
                groove: None,
                launch_mode: crate::state::LaunchMode::default(),
                launch_quantization: crate::state::LaunchQuantization::default(),
                loop_enabled: true,
                loop_start_samples: 0,
                loop_end_samples: 0,
            });
            slot.play_stop_icon = Some(true);
            state.selected_scene = Some(1);
        }

        let _ = app.update(Message::TransportPlay);

        assert!(app.transport.live_session_playing);
        let state = app.state.read().expect("state lock poisoned");
        let runtime = state
            .slot_runtimes
            .get(&("Track 1".to_string(), 1))
            .expect("scene 1 slot queued");
        assert_eq!(runtime.state, crate::state::SlotPlayState::Queued);
        assert!(
            !state
                .slot_runtimes
                .contains_key(&("Track 1".to_string(), 0)),
            "scene 0 must not start when scene 1 is selected"
        );
    }

    #[test]
    fn core_toggle_loop_and_punch_require_ranges() {
        let mut app = Maolan::default();

        let _ = app.update(Message::ToggleLoop);
        let _ = app.update(Message::TogglePunch);
        assert!(!app.transport.loop_enabled);
        assert!(!app.transport.punch_enabled);

        app.transport.loop_range_samples = Some((10, 20));
        app.transport.punch_range_samples = Some((30, 40));
        let _ = app.update(Message::ToggleLoop);
        let _ = app.update(Message::TogglePunch);

        assert!(app.transport.loop_enabled);
        assert!(app.transport.punch_enabled);
    }

    #[test]
    fn stop_after_recording_disarms_record_toggle() {
        let mut app = Maolan::default();
        app.transport.record_armed = true;
        app.transport.playing = true;

        let _ = app.update(Message::TransportStop);

        assert!(!app.transport.playing);
        assert!(
            !app.transport.record_armed,
            "stopping the transport after a recording turns the arm toggle off"
        );
    }

    #[test]
    fn stop_while_armed_but_idle_keeps_record_toggle() {
        let mut app = Maolan::default();
        app.transport.record_armed = true;
        app.transport.playing = false;

        let _ = app.update(Message::TransportStop);

        assert!(
            app.transport.record_armed,
            "stop without playback does not cancel an upcoming recording"
        );
    }

    fn group_resize_app(shift: bool) -> (Maolan, usize, usize, usize) {
        let mut app = Maolan {
            size: maolan_widgets::iced::Size::new(1200.0, 800.0),
            ..Maolan::default()
        };
        app.ui.zoom_visible_bars = 1.0;
        app.timing.snap_mode = crate::message::SnapMode::NoSnap;
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.shift = shift;
            let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
            a.audio.clips.push(crate::state::AudioClip {
                name: "a.wav".to_string(),
                start: 1000,
                length: 4800,
                offset: 0,
                max_length_samples: 48_000,
                ..Default::default()
            });
            let mut b = crate::state::Track::new("b".to_string(), 0.0, 2, 2, 0, 0);
            b.audio.clips.push(crate::state::AudioClip {
                name: "b.wav".to_string(),
                start: 2000,
                length: 9600,
                offset: 0,
                max_length_samples: 48_000,
                ..Default::default()
            });
            state.tracks.push(a);
            state.tracks.push(b);
            for track in ["a", "b"] {
                state.selected_clips.insert(crate::state::ClipId {
                    track_idx: track.to_string(),
                    clip_idx: 0,
                    kind: maolan_engine::kind::Kind::Audio,
                });
            }
        }
        let pps = app.pixels_per_sample().max(1.0e-6);
        // The resize handler truncates the pixel delta to whole samples.
        let delta_samples = (100.0 / pps) as usize;
        (app, delta_samples, 4800, 9600)
    }

    #[test]
    fn group_clip_resize_applies_to_all_selected_clips() {
        let (mut app, delta, initial_a, initial_b) = group_resize_app(false);

        let _ = app.update(Message::ClipResizeStart(
            maolan_engine::kind::Kind::Audio,
            "a".to_string(),
            0,
            true,
        ));
        let _ = app.update(Message::MouseMoved(
            maolan_widgets::iced::mouse::Event::CursorMoved {
                position: maolan_widgets::iced::Point::new(100.0, 0.0),
            },
        ));
        let _ = app.update(Message::MouseReleased);

        let state = app.state.read().expect("state lock poisoned");
        let a = &state.tracks[0].audio.clips[0];
        let b = &state.tracks[1].audio.clips[0];
        assert_eq!(a.start, 1000, "right-side resize keeps starts");
        assert_eq!(b.start, 2000);
        assert_eq!(
            a.length,
            (initial_a + delta).min(48_000),
            "dragged clip resized by the mouse delta"
        );
        assert_eq!(
            b.length,
            (initial_b + delta).min(48_000),
            "the other selected clip resized by the same delta"
        );
    }

    #[test]
    fn group_clip_stretch_scales_all_selected_clips() {
        let (mut app, delta, initial_a, initial_b) = group_resize_app(true);

        let _ = app.update(Message::ClipResizeStart(
            maolan_engine::kind::Kind::Audio,
            "a".to_string(),
            0,
            true,
        ));
        let _ = app.update(Message::MouseMoved(
            maolan_widgets::iced::mouse::Event::CursorMoved {
                position: maolan_widgets::iced::Point::new(100.0, 0.0),
            },
        ));
        let _ = app.update(Message::MouseReleased);

        let state = app.state.read().expect("state lock poisoned");
        let a = &state.tracks[0].audio.clips[0];
        let b = &state.tracks[1].audio.clips[0];
        let ratio = (initial_a + delta) as f32 / initial_a as f32;
        assert_eq!(a.length, initial_a + delta);
        assert_eq!(
            b.length,
            (initial_b as f32 * ratio).round() as usize,
            "the other selected clip stretched by the same ratio"
        );
    }

    #[test]
    fn simple_ui_render_mode_disables_normalize() {
        let mut app = Maolan {
            transfer: TransferState {
                export_format_flac: true,
                export_normalize: true,
                ..Default::default()
            },
            ..Maolan::default()
        };
        let surround = crate::state::Track::new("Surround".to_string(), 0.0, 1, 4, 0, 0);
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.selected.insert("Surround".to_string());
            state.tracks.push(surround);
        }

        let _ = app.update(Message::ExportRenderModeSelected(
            ExportRenderMode::StemsPostFader,
        ));
        assert!(!app.transfer.export_normalize);
        assert!(app.transfer.export_format_flac);
    }

    #[test]
    fn simple_ui_hw_settings_clamp_numeric_values() {
        let mut app = Maolan::default();

        let _ = app.update(Message::HWSampleRateChanged(0));
        let _ = app.update(Message::HWPeriodFramesChanged(3));
        let _ = app.update(Message::HWNPeriodsChanged(0));
        let _ = app.update(Message::HWSyncModeToggled(true));

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.hw_sample_rate_hz, 1);
        assert_eq!(state.oss_period_frames, 4);
        assert_eq!(state.oss_nperiods, 1);
        assert!(state.oss_sync_mode);
    }

    #[test]
    fn track_selection_modifier_messages_require_loaded_hw() {
        let mut app = Maolan::default();
        app.state.write().expect("state lock poisoned").hw_loaded = false;

        let _ = app.update(Message::ShiftPressed);
        assert!(!app.state.read().expect("state lock poisoned").shift);

        app.state.write().expect("state lock poisoned").hw_loaded = true;
        let _ = app.update(Message::ShiftPressed);
        assert!(app.state.read().expect("state lock poisoned").shift);
        let _ = app.update(Message::CtrlPressed);
        assert!(app.state.read().expect("state lock poisoned").ctrl);
    }

    #[test]
    fn remove_selected_plugin_graph_connection_works_without_loaded_hw() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.hw_loaded = false;
            state.view = crate::state::View::TrackPlugins;
            state.plugin_graph_track = Some("Track".to_string());
            state.plugin_graph_selected_connections.insert(0);
            state
                .plugin_graph_connections
                .push(maolan_engine::message::PluginGraphConnection {
                    from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
                    to_port: 0,
                    kind: Kind::Audio,
                });
        }

        let _ = app.update(Message::Remove);

        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .plugin_graph_selected_connections
                .is_empty()
        );
    }

    #[test]
    fn remove_prefers_selected_connection_over_selected_viewed_track() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.view = crate::state::View::Workspace;
            state.hw_loaded = true;
            state.selected.insert("Synth".to_string());
            state.plugin_graph_track = Some("Synth".to_string());
            state.connection_view_selection =
                crate::state::ConnectionViewSelection::Connections(HashSet::from([0]));
            state.connections.push(crate::state::Connection {
                from_track: "Synth".to_string(),
                from_port: 0,
                to_track: "master".to_string(),
                to_port: 0,
                kind: Kind::Audio,
            });
        }

        let _ = app.update(Message::Remove);

        let state = app.state.read().expect("state lock poisoned");
        assert!(matches!(
            state.connection_view_selection,
            crate::state::ConnectionViewSelection::None
        ));
        assert_ne!(
            state.message,
            "Cannot delete 'Synth' while its connections are being viewed"
        );
    }

    #[test]
    fn track_connect_response_updates_internal_graph_cache_not_track_connections() {
        let mut app = Maolan::default();

        let _ = app.update(Message::Response(Ok(Action::TrackConnectAudio {
            track_name: "Synth".to_string(),
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
        })));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.connections.is_empty());
        let cached = state.connectable_connections_by_track.get("Synth").unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].from, ConnectableRef::TrackInput);
        assert_eq!(cached[0].to, ConnectableRef::TrackOutput);
        assert_eq!(
            state.message,
            "Connected Synth track input:0 -> track output:0"
        );
    }

    #[test]
    fn track_disconnect_response_reports_internal_graph_not_hardware_route() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.plugin_graph_track = Some("Synth".to_string());
            state.connectable_connections.push(ConnectableConnection {
                from: ConnectableRef::TrackInput,
                from_port: 0,
                to: ConnectableRef::TrackOutput,
                to_port: 0,
                kind: Kind::Audio,
            });
            let connectable_connections = state.connectable_connections.clone();
            state
                .connectable_connections_by_track
                .insert("Synth".to_string(), connectable_connections);
        }

        let _ = app.update(Message::Response(Ok(Action::TrackDisconnectAudio {
            track_name: "Synth".to_string(),
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
        })));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.connections.is_empty());
        assert!(state.connectable_connections.is_empty());
        assert_eq!(
            state.message,
            "Disconnected Synth track input:0 -> track output:0"
        );
        assert!(!state.message.contains("hw:in"));
        assert!(!state.message.contains("hw:out"));
    }

    #[test]
    fn plugin_connect_response_updates_active_plugin_graph_immediately() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .plugin_graph_track = Some("Synth".to_string());

        let _ = app.update(Message::Response(Ok(Action::TrackConnectPluginAudio {
            track_name: "Synth".to_string(),
            from_node: maolan_engine::message::PluginGraphNode::TrackInput,
            from_port: 0,
            to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
            to_port: 0,
        })));

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.plugin_graph_connections.len(), 1);
        assert_eq!(
            state.plugin_graph_connections[0].from_node,
            maolan_engine::message::PluginGraphNode::TrackInput
        );
        assert_eq!(
            state.plugin_graph_connections[0].to_node,
            maolan_engine::message::PluginGraphNode::TrackOutput
        );
        assert_eq!(
            state.message,
            "Connected Synth track input:0 -> track output:0"
        );
    }

    #[test]
    fn plugin_disconnect_response_updates_active_plugin_graph_immediately() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.plugin_graph_track = Some("Synth".to_string());
            state
                .plugin_graph_connections
                .push(maolan_engine::message::PluginGraphConnection {
                    from_node: maolan_engine::message::PluginGraphNode::TrackInput,
                    from_port: 0,
                    to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
                    to_port: 0,
                    kind: Kind::Audio,
                });
            let plugin_graph_connections = state.plugin_graph_connections.clone();
            state
                .plugin_graphs_by_track
                .insert("Synth".to_string(), (Vec::new(), plugin_graph_connections));
        }

        let _ = app.update(Message::Response(Ok(Action::TrackDisconnectPluginAudio {
            track_name: "Synth".to_string(),
            from_node: maolan_engine::message::PluginGraphNode::TrackInput,
            from_port: 0,
            to_node: maolan_engine::message::PluginGraphNode::TrackOutput,
            to_port: 0,
        })));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.plugin_graph_connections.is_empty());
        assert_eq!(
            state.message,
            "Disconnected Synth track input:0 -> track output:0"
        );
    }

    #[test]
    fn track_selection_select_track_ctrl_adds_to_existing_selection() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.ctrl = true;
            state.selected.insert("A".to_string());
            state.connection_view_selection =
                crate::state::ConnectionViewSelection::Tracks(HashSet::from(["A".to_string()]));
        }

        let _ = app.update(Message::SelectTrack("B".to_string()));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.selected.contains("A"));
        assert!(state.selected.contains("B"));
        match &state.connection_view_selection {
            crate::state::ConnectionViewSelection::Tracks(set) => {
                assert!(set.contains("A"));
                assert!(set.contains("B"));
            }
            other => panic!("unexpected selection: {other:?}"),
        }
    }

    #[test]
    fn track_selection_double_click_schedules_open_plugins() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .connections_last_track_click = Some(("Track".to_string(), Instant::now()));

        let _ = app.update(Message::SelectTrack("Track".to_string()));
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .connections_last_track_click
                .is_none()
        );
    }

    #[test]
    fn track_setup_toggle_ignores_folder_tracks() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Folder".to_string(),
                0.0,
                0,
                0,
                0,
                0,
            ));
        app.state.write().expect("state lock poisoned").tracks[0].is_folder = true;

        let _ = app.update(Message::TrackSetupToggle("Folder".to_string()));

        assert!(!app.state.read().expect("state lock poisoned").tracks[0].setup_open);
    }

    #[test]
    fn track_setup_toggle_expands_narrow_tracks_panel() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tracks_width = Length::Fixed(200.0);
            state.tracks.push(crate::state::Track::new(
                "Track".to_string(),
                0.0,
                0,
                0,
                0,
                0,
            ));
        }

        let _ = app.update(Message::TrackSetupToggle("Track".to_string()));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.tracks[0].setup_open);
        assert_eq!(state.tracks_width, Length::Fixed(338.6557));
    }

    #[test]
    fn track_setup_toggle_leaves_wide_tracks_panel_alone() {
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.tracks_width = Length::Fixed(420.0);
            state.tracks.push(crate::state::Track::new(
                "Track".to_string(),
                0.0,
                0,
                0,
                0,
                0,
            ));
        }

        let _ = app.update(Message::TrackSetupToggle("Track".to_string()));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.tracks[0].setup_open);
        assert_eq!(state.tracks_width, Length::Fixed(420.0));
    }

    #[test]
    fn track_toggle_phase_ignores_folder_tracks() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Folder".to_string(),
                0.0,
                0,
                0,
                0,
                0,
            ));
        app.state.write().expect("state lock poisoned").tracks[0].is_folder = true;

        let _ = app.update(Message::Response(Ok(Action::TrackTogglePhase(
            "Folder".to_string(),
        ))));

        assert!(!app.state.read().expect("state lock poisoned").tracks[0].phase_inverted);
    }

    #[test]
    fn session_io_save_folder_selected_none_cancels_pending_exit() {
        let mut app = Maolan {
            session_ops: SessionOpsState {
                pending_exit_after_save: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::SaveFolderSelected(None));

        assert!(!app.session_ops.pending_exit_after_save);
        assert_eq!(
            app.state.read().expect("state lock poisoned").message,
            "Close cancelled"
        );
    }

    #[test]
    fn session_io_record_folder_selected_none_clears_pending_record() {
        let mut app = Maolan {
            transport: TransportUiState {
                pending_record_after_save: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::RecordFolderSelected(None));
        assert!(!app.transport.pending_record_after_save);
    }

    #[test]
    fn session_io_open_folder_selected_without_autosave_sets_loading_state() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("maolan_open_session_{unique}"));
        fs::create_dir_all(&path).expect("create session dir");
        let mut app = Maolan {
            rec: RecordingPreviewState {
                recording_preview_start_sample: Some(1),
                recording_preview_sample: Some(2),
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::OpenFolderSelected(Some(path.clone())));
        assert_eq!(app.session_dir.as_ref(), Some(&path));
        assert_eq!(
            app.state.read().expect("state lock poisoned").message,
            "Loading session..."
        );
        assert!(app.rec.recording_preview_start_sample.is_none());

        fs::remove_dir_all(path).expect("cleanup session dir");
    }

    #[test]
    fn transport_set_loop_and_punch_range_normalize_invalid_ranges() {
        let mut app = Maolan::default();

        let _ = app.update(Message::SetLoopRange(Some((20, 10))));
        let _ = app.update(Message::SetPunchRange(Some((40, 10))));
        assert!(app.transport.loop_range_samples.is_none());
        assert!(app.transport.punch_range_samples.is_none());
        assert!(!app.transport.loop_enabled);
        assert!(!app.transport.punch_enabled);

        let _ = app.update(Message::SetLoopRange(Some((10, 20))));
        let _ = app.update(Message::SetPunchRange(Some((30, 40))));
        assert_eq!(app.transport.loop_range_samples, Some((10, 20)));
        assert_eq!(app.transport.punch_range_samples, Some((30, 40)));
        assert!(app.transport.loop_enabled);
        assert!(app.transport.punch_enabled);
    }

    #[test]
    fn transport_playback_tick_updates_tempo_and_time_signature_inputs() {
        let mut app = Maolan {
            timing: TimingState {
                last_sent_tempo_bpm: None,
                last_sent_time_signature: None,
                ..Default::default()
            },
            prefs_midi_clock_master: None,
            ..Maolan::default()
        };

        let _ = app.update(Message::PlaybackTick);

        assert_eq!(app.timing.tempo_input, "120.00");
        assert_eq!(app.timing.time_signature_num_input, "4");
        assert_eq!(app.timing.time_signature_denom_input, "4");
        assert_eq!(app.timing.last_sent_tempo_bpm, Some(120.0));
        assert_eq!(app.timing.last_sent_time_signature, Some((4, 4)));
    }

    #[test]
    fn confirm_close_cancel_clears_modal_and_resets_exit_flag() {
        let mut app = Maolan {
            modal: Some(Show::UnsavedChanges),
            session_ops: SessionOpsState {
                pending_exit_after_save: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::ConfirmCloseCancel);

        assert!(app.modal.is_none());
        assert!(!app.session_ops.pending_exit_after_save);
        assert_eq!(
            app.state.read().expect("state lock poisoned").message,
            "Close cancelled"
        );
    }

    #[test]
    fn escape_pressed_closes_add_track_modal_and_marker_dialog() {
        let mut app = Maolan {
            modal: Some(Show::AddTrack),
            ..Maolan::default()
        };
        app.track_marker.open(crate::state::MarkerDialog {
            sample: 10,
            marker_index: None,
            name: "Marker".to_string(),
        });

        let _ = app.update(Message::EscapePressed);
        assert!(app.modal.is_none());
        assert!(app.track_marker.is_open());

        let _ = app.update(Message::EscapePressed);
        assert!(!app.track_marker.is_open());
    }

    #[test]
    fn escape_pressed_closes_audio_editor() {
        let mut app = Maolan::default();
        app.state.write().expect("state lock poisoned").view = crate::state::View::AudioEditor;

        let _ = app.update(Message::EscapePressed);

        assert!(matches!(
            app.state.read().expect("state lock poisoned").view,
            crate::state::View::Workspace
        ));
    }

    #[test]
    fn add_track_submit_rejects_duplicate_name() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Existing".to_string(),
                0.0,
                1,
                1,
                0,
                0,
            ));
        app.modal = Some(Show::AddTrack);
        app.add_track
            .update(&Message::AddTrack(crate::message::AddTrack::Name(
                "Existing".to_string(),
            )));

        let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

        assert_eq!(
            app.state.read().expect("state lock poisoned").tracks.len(),
            1
        );
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .message
                .contains("Track 'Existing' already exists"),
            "expected error message, got: {}",
            app.state.read().expect("state lock poisoned").message
        );
        assert!(app.modal.is_some());
    }

    #[test]
    fn add_folder_submit_rejects_duplicate_name() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Existing".to_string(),
                0.0,
                1,
                1,
                0,
                0,
            ));
        app.modal = Some(Show::AddFolder);
        app.add_track
            .update(&Message::AddTrack(crate::message::AddTrack::Name(
                "Existing".to_string(),
            )));
        app.add_track
            .update(&Message::AddTrack(crate::message::AddTrack::IsFolder(true)));

        let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

        assert_eq!(
            app.state.read().expect("state lock poisoned").tracks.len(),
            1
        );
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .tracks
                .iter()
                .all(|t| !t.is_folder),
            "existing track should not have been converted to folder"
        );
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .message
                .contains("Track 'Existing' already exists"),
            "expected error message, got: {}",
            app.state.read().expect("state lock poisoned").message
        );
        assert!(app.modal.is_some());
    }

    #[test]
    fn live_view_add_track_submit_ensures_session_slots() {
        let mut app = Maolan::default();

        let _ = app.update(Message::Show(Show::AddTrack));
        assert!(matches!(app.modal, Some(Show::AddTrack)));
        app.add_track
            .update(&Message::AddTrack(crate::message::AddTrack::Name(
                "Live Track".to_string(),
            )));

        let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

        assert!(app.modal.is_none());
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .session
                .slots
                .contains_key("Live Track"),
            "expected session slots to be created for the new track"
        );
    }

    #[test]
    fn live_view_add_track_rejects_duplicate_name() {
        let mut app = Maolan::default();
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(crate::state::Track::new(
                "Live Track".to_string(),
                0.0,
                1,
                1,
                0,
                0,
            ));

        let _ = app.update(Message::Show(Show::AddTrack));
        app.add_track
            .update(&Message::AddTrack(crate::message::AddTrack::Name(
                "Live Track".to_string(),
            )));

        let _ = app.update(Message::AddTrack(crate::message::AddTrack::Submit));

        assert_eq!(
            app.state.read().expect("state lock poisoned").tracks.len(),
            1
        );
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .message
                .contains("Track 'Live Track' already exists"),
            "expected error message, got: {}",
            app.state.read().expect("state lock poisoned").message
        );
        assert!(app.modal.is_some());
    }

    #[test]
    fn set_snap_mode_updates_state() {
        let mut app = Maolan::default();

        let _ = app.update(Message::SetSnapMode(SnapMode::Sixteenth));

        assert_eq!(app.timing.snap_mode, SnapMode::Sixteenth);
    }

    #[test]
    fn set_midi_snap_mode_updates_state() {
        let mut app = Maolan::default();

        let _ = app.update(Message::SetMidiSnapMode(SnapMode::Beat));

        assert_eq!(app.timing.midi_snap_mode, SnapMode::Beat);
    }

    #[test]
    fn recording_preview_tick_tracks_current_sample_and_respects_punch() {
        let mut app = Maolan {
            transport: TransportUiState {
                playing: true,
                record_armed: true,
                transport_samples: 96.0,
                ..Default::default()
            },
            rec: RecordingPreviewState {
                recording_preview_start_sample: Some(0),
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::RecordingPreviewTick);
        assert_eq!(app.rec.recording_preview_sample, Some(96));

        app.transport.punch_enabled = true;
        app.transport.punch_range_samples = Some((100, 120));
        let _ = app.update(Message::RecordingPreviewTick);
        assert!(app.rec.recording_preview_sample.is_none());
    }

    #[test]
    fn recording_preview_uses_capture_peaks_and_ignores_late_replies() {
        let mut app = Maolan {
            transport: TransportUiState {
                playing: true,
                record_armed: true,
                transport_samples: 64.0,
                ..Default::default()
            },
            rec: RecordingPreviewState {
                recording_preview_start_sample: Some(0),
                ..Default::default()
            },
            ..Maolan::default()
        };
        let mut track = crate::state::Track::new("Track".to_string(), 0.0, 1, 2, 0, 0);
        track.armed = true;
        track.meter_out_db = vec![-6.0, -90.0];
        app.state
            .write()
            .expect("state lock poisoned")
            .tracks
            .push(track);

        let _ = app.update(Message::RecordingPreviewPeaksTick);
        assert!(app.rec.recording_preview_peaks.is_empty());
        let reply = maolan_engine::message::QueryReply::RecordingPeaks(vec![
            maolan_engine::message::RecordingPeakPreview {
                track_name: "Track".into(),
                start_sample: 12,
                length_samples: 48_000,
                peaks: std::sync::Arc::new(vec![vec![[-0.8, 0.2]], vec![[-0.4, 0.9]]]),
            },
        ]);
        let _ = app.update(Message::EngineQueryReply(reply.clone()));
        let preview = app
            .rec
            .recording_preview_peaks
            .get("Track")
            .expect("preview peaks");
        assert_eq!(preview.start_sample, 12);
        assert_eq!(preview.length_samples, 48_000);
        assert_eq!(preview.peaks[0], vec![[-0.8, 0.2]]);
        // The second output meter was silent; captured audio still draws.
        assert_eq!(preview.peaks[1], vec![[-0.4, 0.9]]);
        app.rec.stop_recording_preview();
        let _ = app.update(Message::EngineQueryReply(reply));
        assert!(app.rec.recording_preview_peaks.is_empty());
    }

    #[test]
    fn zoom_and_scroll_messages_clamp_and_update_positions() {
        let mut app = Maolan {
            size: Size::new(800.0, 600.0),
            ui: UiState {
                zoom_visible_bars: 8.0,
                editor_scroll_origin_samples: 10_000.0,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::ZoomSliderChanged(0.0));
        assert_eq!(app.ui.zoom_visible_bars, MIN_ZOOM_VISIBLE_BARS);
        assert!(app.ui.editor_scroll_x >= 0.0 && app.ui.editor_scroll_x <= 1.0);

        app.ui.zoom_visible_bars = 8.0;
        let _ = app.update(Message::TimelineZoomByScroll(1.0));
        assert!(app.ui.zoom_visible_bars < 8.0);
        let zoomed_in = app.ui.zoom_visible_bars;
        let _ = app.update(Message::TimelineZoomByScroll(-1.0));
        assert!(app.ui.zoom_visible_bars > zoomed_in);

        app.ui.zoom_visible_bars = MAX_ZOOM_VISIBLE_BARS;
        let _ = app.update(Message::TimelineZoomByScroll(-1.0));
        assert!(app.ui.zoom_visible_bars > MAX_ZOOM_VISIBLE_BARS);

        app.ui.zoom_visible_bars = MIN_ZOOM_VISIBLE_BARS;
        let _ = app.update(Message::TimelineZoomByScroll(1.0));
        assert_eq!(app.ui.zoom_visible_bars, MIN_ZOOM_VISIBLE_BARS);

        let _ = app.update(Message::EditorScrollXChanged(2.0));
        assert_eq!(app.ui.editor_scroll_x, 1.0);

        let _ = app.update(Message::EditorScrollYChanged(-1.0));
        assert_eq!(app.ui.editor_scroll_y, 0.0);

        let _ = app.update(Message::MixerScrollXChanged(0.25));
        assert_eq!(app.ui.mixer_scroll_x, 0.25);
    }

    #[test]
    fn editor_scroll_pixels_updates_scroll_origin() {
        let mut app = Maolan::default();
        let pps = app.pixels_per_sample();
        let _ = app.update(Message::EditorScrollXPixels(1000.0));
        let expected = (1000.0_f32 / pps).clamp(0.0, app.editor_max_scroll_samples());
        assert!(
            (app.ui.editor_scroll_origin_samples - expected).abs() < 1.0,
            "absolute pixel offset converts to the shared sample origin"
        );
        assert!((app.ui.editor_scroll_x - app.editor_scroll_relative_x()).abs() < f32::EPSILON);

        let _ = app.update(Message::EditorScrollXPixels(-20.0));
        assert!(
            app.ui.editor_scroll_origin_samples >= 0.0,
            "negative offsets clamp to the session start"
        );
    }

    #[test]
    fn clip_resize_handle_hover_clears_on_exit() {
        use maolan_engine::kind::Kind;
        let mut app = Maolan::default();
        let hover = |hovered: bool, track: &str, clip: usize| Message::ClipResizeHandleHover {
            kind: Kind::Audio,
            track_idx: track.to_string(),
            clip_idx: clip,
            is_right_side: false,
            hovered,
        };

        let _ = app.update(hover(true, "a", 0));
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle
                .is_some(),
            "hovering a resize edge flags the handle"
        );

        // Leaving the edge zone clears the flag, so the pointer shape can no
        // longer promise a resize when the press would move the clip.
        let _ = app.update(hover(false, "a", 0));
        assert!(
            app.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle
                .is_none(),
            "leaving the edge zone clears the flag"
        );

        // Exiting a different clip's handle must not clear the active hover.
        let _ = app.update(hover(true, "a", 1));
        let _ = app.update(Message::ClipResizeHandleHover {
            kind: Kind::Audio,
            track_idx: "b".to_string(),
            clip_idx: 3,
            is_right_side: true,
            hovered: false,
        });
        let flagged = app
            .state
            .read()
            .expect("state lock poisoned")
            .hovered_clip_resize_handle
            .clone();
        assert_eq!(
            flagged,
            Some(("a".to_string(), 1, Kind::Audio, false)),
            "a foreign hover-exit keeps the current flag"
        );
    }

    #[test]
    fn resize_cursor_zone_matches_widget_press_zone() {
        let mut app = Maolan {
            size: maolan_widgets::iced::Size::new(1200.0, 800.0),
            ..Maolan::default()
        };
        app.ui.zoom_visible_bars = 1.0;
        // Read zoom-derived values before taking the write guard:
        // `pixels_per_sample` locks the state itself and the lock is not
        // reentrant.
        let pps = app.pixels_per_sample();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
            a.audio.clips.push(crate::state::AudioClip {
                id: "wide".to_string(),
                name: "wide.wav".to_string(),
                start: 48_000,
                length: 96_000,
                offset: 0,
                ..Default::default()
            });
            // Drawn ~20 px wide: 8 px zones at each edge leave a middle
            // strip for moving.
            a.audio.clips.push(crate::state::AudioClip {
                id: "narrow".to_string(),
                name: "narrow.wav".to_string(),
                start: 480_000,
                length: (20.0 / pps) as usize,
                offset: 0,
                ..Default::default()
            });
            state.tracks.push(a);
        }
        let (y, wide_left, narrow_left) = {
            let state = app.state.read().expect("state lock poisoned");
            let track = &state.tracks[0];
            (
                track.lane_top(maolan_engine::kind::Kind::Audio, 0) + 2.0,
                48_000.0 * pps,
                480_000.0 * pps,
            )
        };
        let hover_at = |app: &mut Maolan, x: f32| {
            let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
                x, y,
            )));
            app.state
                .read()
                .expect("state lock poisoned")
                .hovered_clip_resize_handle
                .clone()
        };
        let audio = maolan_engine::kind::Kind::Audio;

        // 7 px inside the edge: inside the shared 8 px zone. The widget's
        // press zone used to be 5 px, so this exact spot showed the resize
        // cursor but moved the clip.
        assert_eq!(
            hover_at(&mut app, wide_left + 7.0),
            Some(("a".to_string(), 0, audio, false))
        );
        assert_eq!(
            hover_at(&mut app, wide_left + 9.0),
            None,
            "outside the 8 px zone the cursor must not promise a resize"
        );
        // Narrow clip: the zones clamp so the middle stays grabbable for
        // moving and both edges still resize.
        assert_eq!(
            hover_at(&mut app, narrow_left + 7.0),
            Some(("a".to_string(), 1, audio, false))
        );
        assert_eq!(
            hover_at(&mut app, narrow_left + 10.0),
            None,
            "the middle strip of a narrow clip promises a move"
        );
        assert_eq!(
            hover_at(&mut app, narrow_left + 13.0),
            Some(("a".to_string(), 1, audio, true))
        );
        // The zone is half-open like the widget's mouse areas: the pixel at
        // exactly `edge + 8` must not promise a resize the press won't
        // capture.
        assert_eq!(
            hover_at(&mut app, wide_left + 8.0),
            None,
            "the boundary pixel belongs to the move zone"
        );
    }

    #[test]
    fn overlap_hover_follows_topmost_clip() {
        let mut app = Maolan {
            size: maolan_widgets::iced::Size::new(1200.0, 800.0),
            ..Maolan::default()
        };
        app.ui.zoom_visible_bars = 1.0;
        {
            let mut state = app.state.write().expect("state lock poisoned");
            let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
            a.audio.clips.push(crate::state::AudioClip {
                id: "bottom".to_string(),
                name: "bottom.wav".to_string(),
                start: 48_000,
                length: 96_000,
                offset: 0,
                ..Default::default()
            });
            // Drawn on top of (and fully covering) the first clip.
            a.audio.clips.push(crate::state::AudioClip {
                id: "top".to_string(),
                name: "top.wav".to_string(),
                start: 48_000,
                length: 500_000,
                offset: 0,
                ..Default::default()
            });
            state.tracks.push(a);
        }
        let pps = app.pixels_per_sample();
        let (lane_top, lane_h, left, hidden_right) = {
            let state = app.state.read().expect("state lock poisoned");
            let track = &state.tracks[0];
            (
                track.lane_top(maolan_engine::kind::Kind::Audio, 0),
                track
                    .lane_layout()
                    .lane_height_for(maolan_engine::kind::Kind::Audio, 0),
                48_000.0 * pps,
                144_000.0 * pps,
            )
        };
        let audio = maolan_engine::kind::Kind::Audio;
        // iced routes the press to the topmost widget; the hover answer must
        // be identical in both halves of the lane, otherwise the cursor can
        // promise a resize that actually moves the clip.
        for y in [lane_top + 2.0, lane_top + lane_h - 2.0] {
            let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
                hidden_right - 7.0,
                y,
            )));
            assert_eq!(
                app.state
                    .read()
                    .expect("state lock poisoned")
                    .hovered_clip_resize_handle,
                None,
                "inside the top clip's body the cursor must not promise a resize"
            );
            let _ = app.update(Message::EditorMouseMoved(maolan_widgets::iced::Point::new(
                left + 7.0,
                y,
            )));
            assert_eq!(
                app.state
                    .read()
                    .expect("state lock poisoned")
                    .hovered_clip_resize_handle,
                Some(("a".to_string(), 1, audio, false)),
                "a shared edge resizes the topmost clip"
            );
        }
    }

    #[test]
    fn overlapping_recording_responses_preserve_supplied_fades() {
        let mut app = Maolan::default();
        app.state
            .write()
            .unwrap()
            .tracks
            .push(crate::state::Track::new(
                "takes".to_string(),
                0.0,
                1,
                1,
                0,
                0,
            ));
        for (index, (start, length, fade)) in [
            (384_007, 382_976, 240),
            (384_000, 382_976, 240),
            (384_000, 62_983, 240),
            (480_000, 200_000, 960),
        ]
        .into_iter()
        .enumerate()
        {
            let _ = app.update(Message::Response(Ok(Action::AddClip {
                clip_id: format!("take-{index}"),
                name: format!("audio/take-{index}.wav"),
                track_name: "takes".to_string(),
                start,
                length,
                offset: 0,
                input_channel: 0,
                muted: false,
                reversed: false,
                groove: None,
                gain_db: 0.0,
                peaks_file: None,
                kind: Kind::Audio,
                fade_enabled: true,
                fade_in_samples: fade,
                fade_out_samples: fade,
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
            })));
        }
        let state = app.state.read().unwrap();
        let clips = &state.tracks[0].audio.clips;
        assert_eq!(clips.len(), 4);
        for (clip, expected) in clips.iter().zip([240, 240, 240, 960]) {
            assert_eq!(clip.fade_in_samples, expected);
            assert_eq!(clip.fade_out_samples, expected);
        }
    }

    #[test]
    fn fade_resize_clamps_enabled_fades_to_minimum() {
        use maolan_widgets::iced::Point;
        let mut app = Maolan::default();
        let mut track = crate::state::Track::new("t".into(), 0.0, 1, 1, 0, 0);
        track.audio.clips.push(crate::state::AudioClip {
            name: "enabled.wav".into(),
            start: 0,
            length: 10_000,
            fade_enabled: true,
            fade_in_samples: 100,
            ..Default::default()
        });
        track.audio.clips.push(crate::state::AudioClip {
            name: "disabled.wav".into(),
            start: 20_000,
            length: 10_000,
            fade_enabled: false,
            fade_in_samples: 100,
            ..Default::default()
        });
        app.state.write().unwrap().tracks.push(track);

        let drag_fade_in_to_zero = |app: &mut Maolan, clip_idx: usize| {
            // Each drag starts from the same cursor anchor; MouseMoved updates
            // state.cursor, so reset it before every FadeResizeStart.
            app.state.write().unwrap().cursor = Point::new(1000.0, 0.0);
            let _ = app.update(Message::FadeResizeStart {
                kind: Kind::Audio,
                track_idx: "t".to_string(),
                clip_idx,
                is_fade_out: false,
            });
            // Far to the left of the 1000 px start: without the minimum this
            // would compute to 0 samples.
            let _ = app.update(Message::MouseMoved(
                maolan_widgets::iced::mouse::Event::CursorMoved {
                    position: Point::new(0.0, 0.0),
                },
            ));
        };

        drag_fade_in_to_zero(&mut app, 0);
        {
            let state = app.state.read().unwrap();
            assert_eq!(
                state.tracks[0].audio.clips[0].fade_in_samples,
                maolan_engine::message::DEFAULT_FADE_SAMPLES,
                "an enabled fade cannot be dragged below the minimum"
            );
        }

        drag_fade_in_to_zero(&mut app, 1);
        let state = app.state.read().unwrap();
        assert_eq!(
            state.tracks[0].audio.clips[1].fade_in_samples, 0,
            "a disabled fade is not forced to the minimum"
        );
    }

    #[test]
    fn marquee_selects_visible_folder_order_in_both_drag_directions() {
        use maolan_widgets::iced::Point;
        for reverse in [false, true] {
            let mut app = Maolan::default();
            let pps = app.pixels_per_sample().max(1.0e-6);
            let mut folder = crate::state::Track::new("folder".into(), 0.0, 0, 0, 0, 0);
            folder.is_folder = true;
            folder.folder_open = true;
            let folder_height = folder.folder_content_height();
            let make_track = |name: &str| {
                let mut track = crate::state::Track::new(name.into(), 0.0, 2, 2, 0, 0);
                track.audio.clips.push(crate::state::AudioClip {
                    start: 0,
                    length: 48_000,
                    input_channel: 1,
                    ..Default::default()
                });
                track
            };
            let other = make_track("other");
            let other_height = other.height;
            let target = make_track("target");
            let mut child = make_track("child");
            child.parent_track = Some("folder".into());
            let child_height = child.height;
            {
                let mut state = app.state.write().unwrap();
                state.view = crate::state::View::Workspace;
                state.tracks = vec![folder, other, target, child];
                let first = Point::new(1.0, folder_height + 5.0);
                let last = Point::new(
                    (48_000.0 * pps).max(12.0) - 1.0,
                    folder_height + child_height + other_height - 5.0,
                );
                state.clip_marquee_start = Some(if reverse { last } else { first });
                state.clip_marquee_end = Some(if reverse { first } else { last });
            }
            let _ = app.update(Message::MouseReleased);
            let state = app.state.read().unwrap();
            let selected: std::collections::HashSet<_> = state
                .selected_clips
                .iter()
                .map(|clip| clip.track_idx.as_str())
                .collect();
            assert_eq!(
                selected,
                std::collections::HashSet::from(["child", "other"])
            );
        }
    }

    #[test]
    fn marquee_endpoint_uses_editor_coordinates_without_global_mouse_drift() {
        use maolan_widgets::iced::{Point, mouse};
        let mut app = Maolan::default();
        {
            let mut state = app.state.write().unwrap();
            state.view = crate::state::View::Workspace;
            state.mouse_left_down = true;
            state.clip_marquee_start = Some(Point::new(10.0, 20.0));
            state.clip_marquee_end = state.clip_marquee_start;
        }
        let end = Point::new(80.0, 180.0);
        let _ = app.update(Message::EditorMouseMoved(end));
        let _ = app.update(Message::MouseMoved(mouse::Event::CursorMoved {
            position: Point::new(400.0, 500.0),
        }));
        assert_eq!(app.state.read().unwrap().clip_marquee_end, Some(end));
    }

    #[test]
    fn midi_drag_creates_file_after_release_below_closed_folder() {
        use maolan_widgets::iced::{Point, mouse};
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("maolan_midi_drag_{unique}"));
        let mut app = Maolan {
            session_dir: Some(root.clone()),
            ..Maolan::default()
        };
        let mut folder = crate::state::Track::new("folder".into(), 0.0, 0, 0, 0, 0);
        folder.is_folder = true;
        folder.folder_open = false;
        let y = folder.folder_content_height() + 10.0;
        let mut child = crate::state::Track::new("hidden".into(), 0.0, 2, 2, 0, 0);
        child.parent_track = Some("folder".into());
        let midi = crate::state::Track::new("Drums".into(), 0.0, 0, 2, 1, 0);
        {
            let mut state = app.state.write().unwrap();
            state.view = crate::state::View::Workspace;
            state.tracks = vec![folder, child, midi];
        }
        let start = Point::new(10.0, y);
        let end = Point::new(100.0, y);
        let _ = app.update(Message::EditorMouseMoved(start));
        let _ = app.update(Message::MousePressed(mouse::Button::Right));
        let _ = app.update(Message::EditorMouseMoved(start));
        let _ = app.update(Message::EditorMouseMoved(end));
        let _ = app.update(Message::MouseMoved(mouse::Event::CursorMoved {
            position: Point::new(400.0, 500.0),
        }));
        assert_eq!(app.state.read().unwrap().midi_clip_create_end, Some(end));
        let task = app.update(Message::MouseReleased);
        assert!(task.units() > 0, "release must send the AddClip request");
        let bytes = fs::read(root.join("midi/Drums_clip.mid")).expect("created MIDI file");
        midly::Smf::parse(&bytes).expect("valid MIDI file");
        assert!(app.state.read().unwrap().midi_clip_create_start.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    fn clip_move_echo_app() -> Maolan {
        let app = Maolan::default();
        let mut state = app.state.write().expect("state lock poisoned");
        let mut a = crate::state::Track::new("a".to_string(), 0.0, 2, 2, 0, 0);
        for (id, start) in [("a0", 1000usize), ("a1", 2000), ("a2", 3000)] {
            a.audio.clips.push(crate::state::AudioClip {
                id: id.to_string(),
                name: format!("{id}.wav"),
                start,
                length: 500,
                offset: 0,
                ..Default::default()
            });
        }
        state.tracks.push(a);
        state
            .tracks
            .push(crate::state::Track::new("b".to_string(), 0.0, 2, 2, 0, 0));
        drop(state);
        app
    }

    fn clip_move_echo(
        app: &mut Maolan,
        from_track: &str,
        from_index: usize,
        to_track: &str,
        copy: bool,
    ) {
        use maolan_engine::message::{ClipMoveFrom, ClipMoveTo};
        let _ = app.update(Message::Response(Ok(Action::ClipMove {
            kind: maolan_engine::kind::Kind::Audio,
            from: ClipMoveFrom {
                track_name: from_track.to_string(),
                clip_index: from_index,
            },
            to: ClipMoveTo {
                track_name: to_track.to_string(),
                sample_offset: 9000,
                input_channel: 0,
            },
            copy,
        })));
    }

    fn selected_pair(state: &crate::state::StateData) -> Vec<(String, usize)> {
        let mut selected = state
            .selected_clips
            .iter()
            .map(|id| (id.track_idx.clone(), id.clip_idx))
            .collect::<Vec<_>>();
        selected.sort();
        selected
    }

    #[test]
    fn clip_move_echo_shifts_selection_above_removed_index() {
        let mut app = clip_move_echo_app();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            for idx in [0usize, 2] {
                state.selected_clips.insert(crate::state::ClipId {
                    track_idx: "a".to_string(),
                    clip_idx: idx,
                    kind: maolan_engine::kind::Kind::Audio,
                });
            }
        }

        // Move the unselected middle clip to another track.
        clip_move_echo(&mut app, "a", 1, "b", false);

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.tracks[0].audio.clips.len(), 2);
        assert_eq!(state.tracks[1].audio.clips.len(), 1);
        assert_eq!(state.tracks[1].audio.clips[0].id, "a1");
        assert_eq!(
            selected_pair(&state),
            vec![("a".to_string(), 0), ("a".to_string(), 1)],
            "selection follows the index shift after the removal"
        );
    }

    #[test]
    fn clip_move_echo_reanchors_moved_selected_clip() {
        let mut app = clip_move_echo_app();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            state.selected_clips.insert(crate::state::ClipId {
                track_idx: "a".to_string(),
                clip_idx: 1,
                kind: maolan_engine::kind::Kind::Audio,
            });
        }

        // Move the selected clip within its track.
        clip_move_echo(&mut app, "a", 1, "a", false);

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(state.tracks[0].audio.clips.len(), 3);
        assert_eq!(state.tracks[0].audio.clips[2].id, "a1");
        assert_eq!(
            selected_pair(&state),
            vec![("a".to_string(), 2)],
            "the moved clip stays selected at its new index"
        );
    }

    #[test]
    fn clip_move_echo_group_sequence_tracks_each_moved_clip() {
        let mut app = clip_move_echo_app();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            for idx in [1usize, 2] {
                state.selected_clips.insert(crate::state::ClipId {
                    track_idx: "a".to_string(),
                    clip_idx: idx,
                    kind: maolan_engine::kind::Kind::Audio,
                });
            }
        }

        // The group drop moves clips back-to-front (descending index).
        clip_move_echo(&mut app, "a", 2, "a", false);
        clip_move_echo(&mut app, "a", 1, "a", false);

        let state = app.state.read().expect("state lock poisoned");
        let ids = state.tracks[0]
            .audio
            .clips
            .iter()
            .map(|clip| clip.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, vec!["a0", "a2", "a1"]);
        assert_eq!(
            selected_pair(&state),
            vec![("a".to_string(), 1), ("a".to_string(), 2)],
            "both moved clips stay selected after the sequence of echoes"
        );
    }

    #[test]
    fn clip_move_copy_echo_moves_selection_to_new_clips() {
        let mut app = clip_move_echo_app();
        {
            let mut state = app.state.write().expect("state lock poisoned");
            for idx in [0usize, 1] {
                state.selected_clips.insert(crate::state::ClipId {
                    track_idx: "a".to_string(),
                    clip_idx: idx,
                    kind: maolan_engine::kind::Kind::Audio,
                });
            }
        }

        // Ctrl+drag copies both selected clips to another track.
        clip_move_echo(&mut app, "a", 0, "b", true);
        clip_move_echo(&mut app, "a", 1, "b", true);

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(
            state.tracks[0].audio.clips.len(),
            3,
            "sources stay in place"
        );
        assert_eq!(state.tracks[1].audio.clips.len(), 2);
        assert_eq!(
            selected_pair(&state),
            vec![("b".to_string(), 0), ("b".to_string(), 1)],
            "only the newly copied clips remain selected"
        );
    }

    #[test]
    fn piano_scroll_and_zoom_messages_update_state() {
        let mut app = Maolan::default();

        let _ = app.update(Message::PianoZoomXChanged(3.0));
        let _ = app.update(Message::PianoZoomYChanged(2.0));
        let _ = app.update(Message::PianoTimelineZoomByScroll(1.0));
        let _ = app.update(Message::PianoScrollChanged { x: 1.5, y: -1.0 });
        let _ = app.update(Message::PianoScrollXChanged(0.25));
        let _ = app.update(Message::PianoScrollYChanged(0.75));

        let state = app.state.read().expect("state lock poisoned");
        assert!(state.piano_zoom_x > 3.0);
        assert_eq!(state.piano_zoom_y, 2.0);
        assert_eq!(state.piano_scroll_x, 0.25);
        assert_eq!(state.piano_scroll_y, 0.75);
    }

    #[test]
    fn piano_controller_selector_messages_switch_lane_and_sysex_panel() {
        let mut app = Maolan::default();

        let _ = app.update(Message::PianoControllerLaneSelected(
            crate::message::PianoControllerLane::SysEx,
        ));
        {
            let state = app.state.read().expect("state lock poisoned");
            assert_eq!(
                state.piano_controller_lane,
                crate::message::PianoControllerLane::SysEx
            );
            assert!(state.piano_sysex_panel_open);
        }

        let _ = app.update(Message::PianoControllerKindSelected(74));
        let _ = app.update(Message::PianoVelocityKindSelected(
            crate::message::PianoVelocityKind::ReleaseVelocity,
        ));
        let _ = app.update(Message::PianoRpnKindSelected(
            crate::message::PianoRpnKind::FineTuning,
        ));
        let _ = app.update(Message::PianoNrpnKindSelected(
            crate::message::PianoNrpnKind::VibratoDepth,
        ));

        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(
            state.piano_controller_lane,
            crate::message::PianoControllerLane::Nrpn
        );
        assert_eq!(state.piano_controller_kind, 74);
        assert_eq!(
            state.piano_velocity_kind,
            crate::message::PianoVelocityKind::ReleaseVelocity
        );
        assert_eq!(
            state.piano_rpn_kind,
            crate::message::PianoRpnKind::FineTuning
        );
        assert_eq!(
            state.piano_nrpn_kind,
            crate::message::PianoNrpnKind::VibratoDepth
        );
        assert!(!state.piano_sysex_panel_open);
    }

    #[test]
    fn transport_record_toggle_arms_when_session_exists_and_disarms_when_already_armed() {
        let mut app = Maolan {
            session_dir: Some(PathBuf::from("/tmp/session")),
            transport: TransportUiState {
                playing: true,
                ..Default::default()
            },
            ..Maolan::default()
        };

        let _ = app.update(Message::TransportRecordToggle);
        assert!(app.transport.record_armed);
        assert_eq!(app.rec.recording_preview_start_sample, Some(0));

        let _ = app.update(Message::TransportRecordToggle);
        assert!(!app.transport.record_armed);
        assert!(!app.transport.pending_record_after_save);
        assert!(app.rec.recording_preview_start_sample.is_none());
    }

    #[test]
    fn transport_record_toggle_without_session_sets_pending_record() {
        let mut app = Maolan::default();

        let _ = app.update(Message::TransportRecordToggle);

        assert!(app.transport.pending_record_after_save);
        assert!(!app.transport.record_armed);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_maolan_burn_binary_path_prefers_sibling_binary() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("generate-path-test-{unique}"));
        let bin_dir = root.join("target").join("debug");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        let current_exe = bin_dir.join("maolan");
        fs::write(bin_dir.join("maolan-generate"), []).expect("touch sibling");

        let resolved = Maolan::resolve_maolan_burn_binary_path(Some(&current_exe), &root);

        assert_eq!(resolved, Some(bin_dir.join("maolan-generate")));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_maolan_vocal_binary_path_prefers_sibling_binary() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("vocal-path-test-{unique}"));
        let bin_dir = root.join("target").join("debug");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        let current_exe = bin_dir.join("maolan");
        fs::write(bin_dir.join("maolan-vocal"), []).expect("touch sibling");

        let resolved = Maolan::resolve_maolan_vocal_binary_path(Some(&current_exe));

        assert_eq!(resolved, Some(bin_dir.join("maolan-vocal")));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_maolan_burn_binary_path_does_not_probe_parent_directory() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let root = std::env::temp_dir().join(format!("generate-parent-test-{unique}"));
        let bin_dir = root.join("target").join("debug");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        let current_exe = bin_dir.join("maolan");
        let parent_candidate = root.join("target").join("maolan-generate");
        fs::write(&parent_candidate, []).expect("touch parent candidate");

        let resolved = Maolan::resolve_maolan_burn_binary_path(Some(&current_exe), &root);

        assert_eq!(resolved, None);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gui_generate_audio_defaults_match_generate_defaults() {
        let app = Maolan::default();
        assert_eq!(
            app.generate.generate_audio_cfg_scale_input,
            maolan_generate::DEFAULT_CFG_SCALE.to_string()
        );
    }

    #[test]
    fn generate_audio_tags_with_timing_appends_bpm_and_time_signature() {
        assert_eq!(
            Maolan::generate_audio_tags_with_timing("rock, upbeat", 127.6, 7, 8),
            "rock,upbeat,128bpm,7/8 tempo signature"
        );
        assert_eq!(
            Maolan::generate_audio_tags_with_timing("", 120.0, 4, 4),
            "120bpm,4/4 tempo signature"
        );
    }

    #[test]
    fn generate_audio_cfg_scale_input_preserves_decimal_text() {
        let mut app = Maolan::default();
        let _ = app.update(Message::GenerateAudioCfgScaleInput("6.1".to_string()));
        assert_eq!(app.generate.generate_audio_cfg_scale_input, "6.1");
    }

    #[test]
    fn session_message_switches_view_to_session() {
        let mut app = Maolan::default();
        let _ = app.update(Message::Session);
        assert_eq!(
            app.state.read().expect("state lock poisoned").view,
            crate::state::View::Session
        );
    }

    #[test]
    fn workspace_message_switches_view_back_from_session() {
        let mut app = Maolan::default();
        let _ = app.update(Message::Session);
        let _ = app.update(Message::Workspace);
        assert_eq!(
            app.state.read().expect("state lock poisoned").view,
            crate::state::View::Workspace
        );
    }

    #[test]
    fn export_format_extension_returns_correct_extensions() {
        assert_eq!(Maolan::export_format_extension(ExportFormat::Wav), "wav");
        assert_eq!(Maolan::export_format_extension(ExportFormat::Flac), "flac");
        assert_eq!(Maolan::export_format_extension(ExportFormat::Mp3), "mp3");
        assert_eq!(Maolan::export_format_extension(ExportFormat::Ogg), "ogg");
    }

    #[test]
    fn sanitize_export_component_replaces_special_chars() {
        assert_eq!(Maolan::sanitize_export_component("test/file"), "test_file");
        assert_eq!(Maolan::sanitize_export_component("test:file"), "test_file");
        assert_eq!(Maolan::sanitize_export_component("test file"), "test_file");
    }

    #[test]
    fn sanitize_peak_file_component_replaces_special_chars() {
        assert_eq!(
            Maolan::sanitize_peak_file_component("track/name"),
            "track_name"
        );
        assert_eq!(Maolan::sanitize_peak_file_component("clip.wav"), "clip_wav");
    }

    #[test]
    fn build_peak_file_rel_creates_correct_path() {
        let rel = Maolan::build_peak_file_rel("TestTrack", 5, "audio.wav");
        assert!(rel.contains("TestTrack"));
        assert!(rel.contains("5"));
        assert!(rel.ends_with(".json"));
    }

    #[test]
    fn audio_clip_key_is_deterministic() {
        let key1 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
        let key2 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
        assert_eq!(key1, key2);
    }

    #[test]
    fn audio_clip_key_differs_with_params() {
        let key1 = Maolan::audio_clip_key("track1", "clip.wav", 100, 500, 0);
        let key2 = Maolan::audio_clip_key("track1", "clip.wav", 200, 500, 0);
        assert_ne!(key1, key2);
    }

    #[test]
    fn export_base_path_removes_extension() {
        let path = PathBuf::from("/tmp/session/test.wav");
        let base = Maolan::export_base_path(path);
        assert_eq!(base, PathBuf::from("/tmp/session/test"));
    }

    #[test]
    fn sanitize_generated_track_base_name_cleans_input() {
        let sanitized = Maolan::sanitize_generated_track_base_name("My Track with spaces");
        assert!(sanitized.contains("My"));
        assert!(!sanitized.contains(' '));
    }

    #[test]
    fn samples_per_beat_calculation() {
        let app = Maolan::default();
        let spp = app.transport.samples_per_beat(&app.state);

        assert!(spp > 0.0);
    }

    #[test]
    fn samples_per_bar_calculation() {
        let app = Maolan::default();
        let spb = app.transport.samples_per_bar(&app.state);

        assert!(spb > 0.0);
    }

    #[test]
    fn zoom_slider_visible_bars_roundtrip() {
        for i in 0..=20 {
            let position = i as f32 / 20.0;
            let visible = zoom_slider_to_visible_bars(position);
            let back = visible_bars_to_zoom_slider(visible);
            assert!(
                (back - position).abs() < 0.001,
                "Roundtrip failed at position {}",
                position
            );
        }
    }

    #[test]
    fn zoom_slider_min_max() {
        assert_eq!(zoom_slider_to_visible_bars(0.0), MIN_ZOOM_VISIBLE_BARS);
        assert_eq!(zoom_slider_to_visible_bars(1.0), MAX_ZOOM_VISIBLE_BARS);
    }

    #[test]
    fn pixels_per_sample_calculation() {
        let app = Maolan::default();
        let pps = app.pixels_per_sample();
        assert!(pps > 0.0);
    }

    #[test]
    fn editor_width_px_calculation() {
        let app = Maolan::default();
        let width = app.editor_width_px();
        assert!(width >= 0.0);
    }

    #[test]
    fn tracks_width_px_calculation() {
        let app = Maolan::default();
        let width = app.tracks_width_px();
        assert!(width >= 0.0);
    }

    #[test]
    fn snap_interval_samples_returns_positive_value() {
        let app = Maolan::default();
        let interval = app.timing.snap_interval_samples(
            app.transport.samples_per_beat(&app.state),
            app.transport.samples_per_bar(&app.state),
        );

        assert!(interval > 0);
    }

    #[test]
    fn snap_sample_to_bar_returns_valid_sample() {
        let app = Maolan::default();
        let sample = app.timing.snap_sample_to_bar(
            1000.0,
            app.transport.samples_per_beat(&app.state),
            app.transport.samples_per_bar(&app.state),
        );
        assert!(sample < 10000);
    }

    #[test]
    fn beat_pixels_calculation() {
        let app = Maolan::default();
        let bp = app.beat_pixels();
        assert!(bp > 0.0);
    }

    #[test]
    fn scan_track_templates_ignores_directories_without_track_json() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_home = std::env::temp_dir().join(format!("maolan_scan_track_templates_{unique}"));
        let track_templates = temp_home.join(".config/maolan/daw/track_templates");
        let valid = track_templates.join("Valid");
        let invalid = track_templates.join("InvalidSession");
        fs::create_dir_all(&valid).unwrap();
        fs::create_dir_all(&invalid).unwrap();
        File::create(valid.join("track.json")).unwrap();
        File::create(invalid.join("main.json")).unwrap();

        let old_home = std::env::var("HOME").ok();
        unsafe {
            std::env::set_var("HOME", &temp_home);
        }

        let templates = scan_track_templates();

        if let Some(home) = old_home {
            unsafe {
                std::env::set_var("HOME", home);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }

        assert_eq!(templates, vec!["Valid".to_string()]);
        let _ = fs::remove_dir_all(&temp_home);
    }

    #[test]
    fn scan_track_and_folder_templates_splits_by_is_folder() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_home =
            std::env::temp_dir().join(format!("maolan_scan_track_and_folder_templates_{unique}"));
        let track_templates = temp_home.join(".config/maolan/daw/track_templates");
        let folder = track_templates.join("Drums");
        let track = track_templates.join("Synth");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&track).unwrap();
        fs::write(
            folder.join("track.json"),
            r#"{"track":{"name":"Drums","is_folder":true,"audio":{"ins":2,"outs":2},"midi":{"ins":0,"outs":0}}}"#,
        )
        .unwrap();
        fs::write(
            track.join("track.json"),
            r#"{"track":{"name":"Synth","is_folder":false,"audio":{"ins":2,"outs":2},"midi":{"ins":0,"outs":0}}}"#,
        )
        .unwrap();

        let old_home = std::env::var("HOME").ok();
        unsafe {
            std::env::set_var("HOME", &temp_home);
        }

        let (tracks, folders) = scan_track_and_folder_templates();

        if let Some(home) = old_home {
            unsafe {
                std::env::set_var("HOME", home);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }

        assert_eq!(tracks, vec!["Synth".to_string()]);
        assert_eq!(folders, vec!["Drums".to_string()]);
        let _ = fs::remove_dir_all(&temp_home);
    }

    #[test]
    fn is_track_template_folder_reads_is_folder_flag() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_home =
            std::env::temp_dir().join(format!("maolan_is_track_template_folder_{unique}"));
        let track_templates = temp_home.join(".config/maolan/daw/track_templates");
        let folder = track_templates.join("Drums");
        let track = track_templates.join("Synth");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&track).unwrap();
        fs::write(
            folder.join("track.json"),
            r#"{"track":{"name":"Drums","is_folder":true}}"#,
        )
        .unwrap();
        fs::write(
            track.join("track.json"),
            r#"{"track":{"name":"Synth","is_folder":false}}"#,
        )
        .unwrap();

        let old_home = std::env::var("HOME").ok();
        unsafe {
            std::env::set_var("HOME", &temp_home);
        }

        assert!(is_track_template_folder("Drums"));
        assert!(!is_track_template_folder("Synth"));

        if let Some(home) = old_home {
            unsafe {
                std::env::set_var("HOME", home);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }

        let _ = fs::remove_dir_all(&temp_home);
    }

    #[test]
    fn scan_templates_ignores_directories_without_main_json() {
        let _guard = AUDIO_PEAK_TEST_GUARD.lock().expect("lock guard");
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temp_home = std::env::temp_dir().join(format!("maolan_scan_templates_{unique}"));
        let session_templates = temp_home.join(".config/maolan/daw/session_templates");
        let valid = session_templates.join("Valid");
        let invalid = session_templates.join("Invalid");
        fs::create_dir_all(&valid).unwrap();
        fs::create_dir_all(&invalid).unwrap();
        File::create(valid.join("main.json")).unwrap();
        File::create(invalid.join("session.json")).unwrap();

        let old_home = std::env::var("HOME").ok();
        unsafe {
            std::env::set_var("HOME", &temp_home);
        }

        let templates = scan_templates();

        if let Some(home) = old_home {
            unsafe {
                std::env::set_var("HOME", home);
            }
        } else {
            unsafe {
                std::env::remove_var("HOME");
            }
        }

        assert_eq!(templates, vec!["Valid".to_string()]);
        let _ = fs::remove_dir_all(&temp_home);
    }

    #[test]
    fn rewrite_plugin_state_paths_updates_absolute_path_to_relative() {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let session_root = std::env::temp_dir().join(format!("maolan_rewrite_test_{unique}"));
        let data_dir = session_root.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let external = session_root.join("external.wav");
        fs::write(&external, b"dummy").unwrap();

        let mut copied = HashMap::new();
        copied.insert(external.clone(), "data/external.wav".to_string());

        let state = json!(
            session_root
                .join("external.wav")
                .to_string_lossy()
                .to_string()
        );
        let rewritten = Maolan::rewrite_plugin_state_paths(&state, &session_root, &copied);
        assert_eq!(rewritten, json!("data/external.wav"));

        let _ = fs::remove_dir_all(&session_root);
    }

    #[test]
    fn collected_modeler_state_paths_survive_session_relocation() {
        let root = PathBuf::from("/sessions/Sons of Hell");
        let relocated = PathBuf::from("/relocated/Sons of Hell");
        let header = b"maolan-modeler-state-v0.3.0\n";
        let mut payload = json!({
            "NAMPath": root.join("data/model.nam"),
            "IRPath": root.join("data/cab.wav"),
            "NAMPicturePath": root.join("data/amp picture"),
            "IRPicturePath": root.join("data/cab picture"),
            "NAMTone3000Ref": "https://www.tone3000.com/api/v1/models/804527/download/model.nam",
            "NAMDisplayName": "Marshall \"JMP-1\"",
            "params": {"Input": 0.0}
        });
        let mut copied = HashMap::new();
        for name in ["model.nam", "cab.wav", "amp picture", "cab picture"] {
            copied.insert(root.join("data").join(name), format!("data/{name}"));
        }
        let mut bytes = header.to_vec();
        bytes.extend(serde_json::to_vec(&payload).unwrap());
        let state = json!({"bytes": bytes});
        let saved = Maolan::rewrite_plugin_state_paths(&state, &root, &copied);
        let saved_bytes = Maolan::clap_state_from_json(&saved).unwrap().bytes;
        assert!(saved_bytes.starts_with(header));
        for (key, name) in [
            ("NAMPath", "model.nam"),
            ("IRPath", "cab.wav"),
            ("NAMPicturePath", "amp picture"),
            ("IRPicturePath", "cab picture"),
        ] {
            payload[key] = json!(format!("data/{name}"));
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&saved_bytes[header.len()..]).unwrap(),
            payload
        );
        let restored = Maolan::clap_state_from_json_resolved(&saved, &relocated).unwrap();
        assert!(restored.bytes.starts_with(header));
        for key in ["NAMPath", "IRPath", "NAMPicturePath", "IRPicturePath"] {
            payload[key] = json!(relocated.join(payload[key].as_str().unwrap()));
        }
        assert_eq!(
            serde_json::from_slice::<Value>(&restored.bytes[header.len()..]).unwrap(),
            payload
        );
    }

    #[test]
    fn connectable_ref_to_json_maps_plugin_ids_to_indices() {
        let mut id_to_index = std::collections::HashMap::new();
        id_to_index.insert(42usize, 2usize);

        assert_eq!(
            Maolan::connectable_ref_to_json(&ConnectableRef::TrackInput, &id_to_index),
            Some(json!({"type": "track_input"}))
        );
        assert_eq!(
            Maolan::connectable_ref_to_json(
                &ConnectableRef::ChildTrack("Child".to_string()),
                &id_to_index
            ),
            Some(json!({"type": "child_track", "name": "Child"}))
        );
        assert_eq!(
            Maolan::connectable_ref_to_json(&ConnectableRef::ClapPlugin(42), &id_to_index),
            Some(json!({"type": "clap_plugin", "plugin_index": 2}))
        );
        assert_eq!(
            Maolan::connectable_ref_to_json(&ConnectableRef::ClapPlugin(99), &id_to_index),
            None
        );
    }

    #[test]
    fn connectable_ref_from_json_resolves_plugin_indices_to_ids() {
        let mut index_to_id = std::collections::HashMap::new();
        index_to_id.insert(2usize, 42usize);

        assert_eq!(
            Maolan::connectable_ref_from_json(&json!({"type": "track_input"}), &index_to_id),
            Some(ConnectableRef::TrackInput)
        );
        assert_eq!(
            Maolan::connectable_ref_from_json(
                &json!({"type": "child_track", "name": "Child"}),
                &index_to_id
            ),
            Some(ConnectableRef::ChildTrack("Child".to_string()))
        );
        assert_eq!(
            Maolan::connectable_ref_from_json(
                &json!({"type": "clap_plugin", "plugin_index": 2}),
                &index_to_id
            ),
            Some(ConnectableRef::ClapPlugin(42))
        );
        assert_eq!(
            Maolan::connectable_ref_from_json(
                &json!({"type": "clap_plugin", "plugin_index": 99}),
                &index_to_id
            ),
            None
        );
    }

    #[test]
    fn connectable_connection_to_json_skips_unknown_plugin_ids() {
        let id_to_index = std::collections::HashMap::new();
        let child_plugin = ConnectableConnection {
            from: ConnectableRef::ChildTrack("Child".to_string()),
            from_port: 0,
            to: ConnectableRef::ClapPlugin(7),
            to_port: 1,
            kind: Kind::Audio,
        };

        assert_eq!(
            Maolan::connectable_connection_to_json(&child_plugin, &id_to_index),
            None
        );
    }

    #[test]
    fn is_user_connectable_connection_detects_child_plugin_edges() {
        let child_plugin = ConnectableConnection {
            from: ConnectableRef::ChildTrack("Child".to_string()),
            from_port: 0,
            to: ConnectableRef::ClapPlugin(0),
            to_port: 0,
            kind: Kind::Audio,
        };
        let track_io = ConnectableConnection {
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
            kind: Kind::Audio,
        };
        let track_to_plugin = ConnectableConnection {
            from: ConnectableRef::TrackInput,
            from_port: 0,
            to: ConnectableRef::ClapPlugin(0),
            to_port: 0,
            kind: Kind::Audio,
        };
        let plugin_to_track = ConnectableConnection {
            from: ConnectableRef::ClapPlugin(0),
            from_port: 0,
            to: ConnectableRef::TrackOutput,
            to_port: 0,
            kind: Kind::Audio,
        };
        let plugin_to_plugin = ConnectableConnection {
            from: ConnectableRef::ClapPlugin(0),
            from_port: 0,
            to: ConnectableRef::Vst3Plugin(1),
            to_port: 0,
            kind: Kind::Audio,
        };

        assert!(Maolan::is_user_connectable_connection(&child_plugin));
        assert!(!Maolan::is_user_connectable_connection(&track_io));
        assert!(Maolan::is_user_connectable_connection(&track_to_plugin));
        assert!(Maolan::is_user_connectable_connection(&plugin_to_track));
        assert!(Maolan::is_user_connectable_connection(&plugin_to_plugin));
    }
}
