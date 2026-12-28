use super::{
    AUDIO_PEAK_UPDATES, AutomationWriteKey, CLIENT, MIN_CLIP_WIDTH_PX, Maolan,
    TouchAutomationOverride, platform,
};
mod automation;
mod automation_actions;
mod autosave;
mod clip_actions;
mod clips;
pub(crate) mod dispatch;
mod editing;
mod hw;
mod pitch;
mod pitch_cache;
#[cfg(all(test, unix))]
mod tests;
mod types;
pub(crate) use self::types::AutomationTrackView;
use self::types::{MidiMappingsFile, MidiMappingsGlobalFile, MidiMappingsTrackFile};

#[cfg(unix)]
use crate::state::AudioDeviceOption;
use crate::{
    connections,
    consts::gui_update_mod::ATTACK_ALPHA,
    consts::state_ids::METRONOME_TRACK_ID,
    consts::widget_piano::PITCH_MAX,
    consts::{
        MAX_TEMPO_BPM, MIN_TEMPO_BPM,
        gui::{AUTOSAVE_SNAPSHOT_INTERVAL, METER_QUANTIZE_STEP_DB},
    },
    message::{
        ClipPitchCorrectionRequest, ClipStretchRequest, ClipStretchResult, ExportNormalizeMode,
        ExportRenderMode, Message, PianoScale, Show, TrackAutomationMode, TrackAutomationTarget,
    },
    platform_caps,
    state::{
        ConnectionViewSelection, PianoData, PianoSysExPoint, Resizing, TempoPoint,
        TimeSignaturePoint, Track, TrackAutomationLane, TrackAutomationPoint, View,
        engine_note_to_widgets, mpe_engine_to_widgets, mpe_widgets_to_engine, piano_note_to_engine,
    },
    ui_timing::DOUBLE_CLICK,
    widget::midi_edit::{CTRL_SCROLL_ID, KEYS_SCROLL_ID, NOTES_SCROLL_ID, SYSEX_SCROLL_ID},
    workspace::{
        EDITOR_SCROLL_ID, EDITOR_TIMELINE_SCROLL_ID, PIANO_RULER_SCROLL_ID, PIANO_TEMPO_SCROLL_ID,
        TRACKS_SCROLL_ID, WORKSPACE_RULER_SCROLL_ID, WORKSPACE_TEMPO_SCROLL_ID,
    },
};
use maolan_engine::message::PluginGraphPlugin;
use maolan_engine::{
    history,
    kind::Kind,
    message::{
        Action, ClipMoveFrom, ClipMoveTo, DEFAULT_FADE_SAMPLES, Message as EngineMessage,
        OfflineAutomationLane, OfflineAutomationPoint, OfflineAutomationTarget, SessionAction,
        SessionSlotState as EngineSessionSlotState, clamp_fade_samples,
    },
};
use maolan_widgets::iced::widget::{Id, operation};
use maolan_widgets::iced::{Length, Point, Task, mouse};
use rfd::AsyncFileDialog;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    io,
    process::exit,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedPitchCorrectionPoint {
    #[serde(default)]
    note_id: Option<u64>,
    start_sample: usize,
    length_samples: usize,
    detected_midi_pitch: f32,
    target_midi_pitch: f32,
    clarity: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedPitchCorrectionFile {
    source_name: String,
    source_offset: usize,
    source_length: usize,
    #[serde(default)]
    detector: maolan_engine::message::PitchCorrectionDetector,
    source_modified_unix_nanos: Option<u128>,
    raw_points: Vec<CachedPitchCorrectionPoint>,
    clip_length_samples: usize,
    frame_likeness: f32,
}
