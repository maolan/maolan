use crate::keyboard_shortcuts::{ShortcutAction, ShortcutBinding};
use maolan_engine::{kind::Kind, message::Action, midi::mtc::FrameRate};
use maolan_widgets::curve_editor::{CurveEditorMessage, CurvePoint as CurveEditorPoint};
use maolan_widgets::iced::{
    Point, Rectangle, Size, mouse,
    widget::{Id, text_editor},
};
pub use maolan_widgets::midi::{
    MpeExpressionPoint, PianoControllerLane, PianoNrpnKind, PianoRpnKind,
};
use std::net::SocketAddr;
use std::path::PathBuf;

#[cfg(unix)]
use crate::state::AudioDeviceOption;
use crate::state::{AudioBackendOption, KeyMode, NoteName};
use std::fmt;

#[derive(Debug, Clone)]
pub enum Show {
    AddTrack,
    AddFolder,
    TrackPluginList,
    GenericPluginView {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        format: String,
        plugin_id: String,
        name: String,
    },
    GenerateAudio,
    GenerateMidi,
    ExportSettings,
    SessionMetadata,
    Preferences,
    AutosaveRecovery,
    UnsavedChanges,
    Save,
    SaveAs,
    SaveTemplateAs,
    Open,
    About,
    TrackColor {
        track_name: String,
    },
    MpeConfig {
        track_name: String,
    },
    ApplyTemplate {
        track_name: String,
    },
    BranchManager,
    BranchTrackList(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VocalConversionDirection {
    MaleToFemale,
    FemaleToMale,
}

impl VocalConversionDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::MaleToFemale => "male to female",
            Self::FemaleToMale => "female to male",
        }
    }

    pub fn pitch_shift_semitones(self) -> i32 {
        match self {
            Self::MaleToFemale => 12,
            Self::FemaleToMale => -12,
        }
    }

    pub fn output_suffix(self) -> &'static str {
        match self {
            Self::MaleToFemale => "male-to-female",
            Self::FemaleToMale => "female-to-male",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BurnBackendOption {
    Cpu,
    Vulkan,
}

impl BurnBackendOption {
    pub const ALL: [Self; 2] = [Self::Cpu, Self::Vulkan];

    pub fn as_ipc_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vulkan => "vulkan",
        }
    }
}

impl fmt::Display for BurnBackendOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cpu => write!(f, "CPU"),
            Self::Vulkan => write!(f, "Vulkan"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GenerateAudioModelOption {
    #[serde(rename = "happy-new-year")]
    HappyNewYear,
    #[serde(rename = "RL")]
    Rl,
    #[serde(rename = "acestep-turbo")]
    AceStepTurbo,
    #[serde(rename = "acestep-sft")]
    AceStepSft,
}

impl GenerateAudioModelOption {
    pub const ALL: [Self; 4] = [
        Self::HappyNewYear,
        Self::Rl,
        Self::AceStepTurbo,
        Self::AceStepSft,
    ];

    pub fn uses_acestep_lm_selector(self) -> bool {
        matches!(self, Self::AceStepTurbo)
    }
}

impl fmt::Display for GenerateAudioModelOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HappyNewYear => write!(f, "happy-new-year"),
            Self::Rl => write!(f, "RL"),
            Self::AceStepTurbo => write!(f, "acestep-turbo"),
            Self::AceStepSft => write!(f, "acestep-sft"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GenerateMidiModelOption {
    #[serde(rename = "text-to-midi")]
    TextToMidi,
    #[serde(rename = "midi-llm")]
    MidiLlm,
}

impl GenerateMidiModelOption {
    pub const ALL: [Self; 2] = [Self::TextToMidi, Self::MidiLlm];
}

impl fmt::Display for GenerateMidiModelOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TextToMidi => write!(f, "text-to-midi"),
            Self::MidiLlm => write!(f, "midi-llm"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
pub enum GenerateAudioAceStepLmOption {
    #[serde(rename = "0.6B")]
    #[default]
    B0_6,
    #[serde(rename = "1.7B")]
    B1_7,
    #[serde(rename = "4B")]
    B4,
}

impl GenerateAudioAceStepLmOption {
    pub const ALL: [Self; 3] = [Self::B0_6, Self::B1_7, Self::B4];
}

impl fmt::Display for GenerateAudioAceStepLmOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::B0_6 => write!(f, "0.6B"),
            Self::B1_7 => write!(f, "1.7B"),
            Self::B4 => write!(f, "4B"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SnapMode {
    #[default]
    NoSnap,
    Clips,
    Bar,
    #[serde(alias = "Bar/2", alias = "Half")]
    BarHalf,
    Beat,
    Eighth,
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
}

impl fmt::Display for SnapMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSnap => write!(f, "No Snap"),
            Self::Clips => write!(f, "Clips"),
            Self::Bar => write!(f, "Bar"),
            Self::BarHalf => write!(f, "Half"),
            Self::Beat => write!(f, "Beat"),
            Self::Eighth => write!(f, "1/8"),
            Self::Sixteenth => write!(f, "1/16"),
            Self::ThirtySecond => write!(f, "1/32"),
            Self::SixtyFourth => write!(f, "1/64"),
        }
    }
}

impl SnapMode {
    pub fn interval_samples(self, samples_per_beat: f32, samples_per_bar: f32) -> f32 {
        match self {
            SnapMode::NoSnap => 1.0,
            SnapMode::Clips => 1.0,
            SnapMode::Bar => samples_per_bar.max(1.0),
            SnapMode::BarHalf => (samples_per_bar / 2.0).max(1.0),
            SnapMode::Beat => samples_per_beat.max(1.0),
            SnapMode::Eighth => (samples_per_beat / 2.0).max(1.0),
            SnapMode::Sixteenth => (samples_per_beat / 4.0).max(1.0),
            SnapMode::ThirtySecond => (samples_per_beat / 8.0).max(1.0),
            SnapMode::SixtyFourth => (samples_per_beat / 16.0).max(1.0),
        }
    }

    pub fn snap_sample(self, sample: f32, samples_per_beat: f32, samples_per_bar: f32) -> f32 {
        if matches!(self, SnapMode::NoSnap | SnapMode::Clips) {
            return sample.max(0.0);
        }
        let interval = self.interval_samples(samples_per_beat, samples_per_bar);
        ((sample.max(0.0) / interval).round() * interval).max(0.0)
    }

    pub fn snap_sample_drag(
        self,
        sample: f32,
        delta_samples: f32,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> f32 {
        if matches!(self, SnapMode::NoSnap | SnapMode::Clips) {
            return sample.max(0.0);
        }
        let interval = self.interval_samples(samples_per_beat, samples_per_bar);
        if delta_samples >= 0.0 {
            ((sample.max(0.0) / interval).floor() * interval).max(0.0)
        } else {
            ((sample.max(0.0) / interval).ceil() * interval).max(0.0)
        }
    }

    /// Returns the engine launch quantization that matches this snap mode.
    ///
    /// `NoSnap` and `Clips` fall back to `Bar` because the live session grid
    /// always has a defined cycle length.
    pub fn launch_quantization(self) -> maolan_engine::message::LaunchQuantization {
        use maolan_engine::message::LaunchQuantization;
        match self {
            SnapMode::NoSnap | SnapMode::Clips | SnapMode::Bar | SnapMode::BarHalf => {
                LaunchQuantization::Bar
            }
            SnapMode::Beat => LaunchQuantization::Beat,
            SnapMode::Eighth => LaunchQuantization::Eighth,
            SnapMode::Sixteenth => LaunchQuantization::Sixteenth,
            SnapMode::ThirtySecond => LaunchQuantization::ThirtySecond,
            SnapMode::SixtyFourth => LaunchQuantization::SixtyFourth,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PreferencesDeviceOption {
    pub id: String,
    pub label: String,
}

impl fmt::Display for PreferencesDeviceOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

#[derive(Debug, Clone)]
pub enum ModulatorChange {
    Name(String),
    Shape(crate::state::ModulatorShape),
    Rate(crate::state::ModulatorRate),
    Phase(f32),
    Enabled(bool),
    Targets(Vec<crate::state::ModulatorTarget>),
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TrackAutomationTarget {
    Volume,
    Balance,
    MidiCc {
        channel: u8,
        cc: u8,
    },
    Lv2Parameter {
        instance_id: usize,
        index: u32,
        min: f32,
        max: f32,
    },
    Vst3Parameter {
        instance_id: usize,
        param_id: u32,
    },
    #[cfg(target_os = "macos")]
    AuParameter {
        instance_id: usize,
        param_index: u32,
    },
    ClapParameter {
        instance_id: usize,
        param_id: u32,
        min: f64,
        max: f64,
    },
    MixOsc {
        addr: String,
        path: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TrackAutomationMode {
    Read,
    Touch,
    Latch,
    Write,
}

impl fmt::Display for TrackAutomationMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read => write!(f, "Read"),
            Self::Touch => write!(f, "Touch"),
            Self::Latch => write!(f, "Latch"),
            Self::Write => write!(f, "Write"),
        }
    }
}

impl From<maolan_engine::message::TrackAutomationMode> for TrackAutomationMode {
    fn from(mode: maolan_engine::message::TrackAutomationMode) -> Self {
        match mode {
            maolan_engine::message::TrackAutomationMode::Read => Self::Read,
            maolan_engine::message::TrackAutomationMode::Touch => Self::Touch,
            maolan_engine::message::TrackAutomationMode::Latch => Self::Latch,
            maolan_engine::message::TrackAutomationMode::Write => Self::Write,
        }
    }
}

impl From<TrackAutomationMode> for maolan_engine::message::TrackAutomationMode {
    fn from(mode: TrackAutomationMode) -> Self {
        match mode {
            TrackAutomationMode::Read => Self::Read,
            TrackAutomationMode::Touch => Self::Touch,
            TrackAutomationMode::Latch => Self::Latch,
            TrackAutomationMode::Write => Self::Write,
        }
    }
}

impl fmt::Display for TrackAutomationTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Volume => write!(f, "Volume"),
            Self::Balance => write!(f, "Balance"),
            Self::MidiCc { channel, cc } => {
                let name = crate::midi::standard_cc_name(*cc);
                if name.is_empty() {
                    write!(f, "MIDI CC {} (ch {})", cc, channel + 1)
                } else {
                    write!(f, "MIDI CC {} (ch {}) - {}", cc, channel + 1, name)
                }
            }
            Self::Lv2Parameter {
                instance_id, index, ..
            } => write!(f, "LV2 {}:{}", instance_id, index),
            Self::Vst3Parameter {
                instance_id,
                param_id,
            } => write!(f, "VST3 {}:{}", instance_id, param_id),
            #[cfg(target_os = "macos")]
            Self::AuParameter {
                instance_id,
                param_index,
            } => write!(f, "AU {}:{}", instance_id, param_index),
            Self::ClapParameter {
                instance_id,
                param_id,
                ..
            } => write!(f, "CLAP {}:{}", instance_id, param_id),
            Self::MixOsc { addr, path } => write!(f, "MixOSC {addr} {path}"),
        }
    }
}

impl TrackAutomationTarget {
    pub fn is_modulatable(&self) -> bool {
        !matches!(self, Self::MixOsc { .. })
    }

    pub fn default_range(&self) -> (f32, f32) {
        match self {
            Self::Volume => (-90.0, 20.0),
            Self::Balance => (-1.0, 1.0),
            Self::MidiCc { .. } => (0.0, 127.0),
            Self::Vst3Parameter { .. } => (0.0, 1.0),
            #[cfg(target_os = "macos")]
            Self::AuParameter { .. } => (0.0, 1.0),
            Self::ClapParameter { min, max, .. } => (*min as f32, *max as f32),
            Self::Lv2Parameter { min, max, .. } => (*min, *max),
            Self::MixOsc { .. } => (0.0, 1.0),
        }
    }

    /// Returns true if both targets refer to the same controllable parameter.
    ///
    /// Plugin parameter targets are compared by identity (track/plugin/param),
    /// ignoring their stored min/max ranges. This avoids mismatches caused by
    /// converting between f32 and f64 precision in different parts of the UI.
    pub fn same_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Volume, Self::Volume) => true,
            (Self::Balance, Self::Balance) => true,
            (Self::MidiCc { channel: a, cc: b }, Self::MidiCc { channel: c, cc: d }) => {
                a == c && b == d
            }
            (
                Self::Vst3Parameter {
                    instance_id: a,
                    param_id: b,
                },
                Self::Vst3Parameter {
                    instance_id: c,
                    param_id: d,
                },
            ) => a == c && b == d,
            #[cfg(target_os = "macos")]
            (
                Self::AuParameter {
                    instance_id: a,
                    param_index: b,
                },
                Self::AuParameter {
                    instance_id: c,
                    param_index: d,
                },
            ) => a == c && b == d,
            (
                Self::ClapParameter {
                    instance_id: a,
                    param_id: b,
                    ..
                },
                Self::ClapParameter {
                    instance_id: c,
                    param_id: d,
                    ..
                },
            ) => a == c && b == d,
            (
                Self::Lv2Parameter {
                    instance_id: a,
                    index: b,
                    ..
                },
                Self::Lv2Parameter {
                    instance_id: c,
                    index: d,
                    ..
                },
            ) => a == c && b == d,
            (Self::MixOsc { addr: a, path: b }, Self::MixOsc { addr: c, path: d }) => {
                a == c && b == d
            }
            _ => false,
        }
    }
}

impl CurveEditorMessage for Message {
    type Context = (String, TrackAutomationTarget);

    fn draw_line(context: Self::Context, points: Vec<CurveEditorPoint>) -> Self {
        let (track_name, target) = context;
        Message::TrackAutomationLaneInsertPoints {
            track_name,
            target,
            points: points
                .into_iter()
                .map(|point| crate::state::TrackAutomationPoint {
                    sample: point.sample,
                    value: point.value,
                })
                .collect(),
        }
    }

    fn delete_point(context: Self::Context, sample: usize) -> Self {
        let (track_name, target) = context;
        Message::TrackAutomationLaneDeletePoint {
            track_name,
            target,
            sample,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiLaneChannelSelection {
    Omni,
    Channel(u8),
}

impl MidiLaneChannelSelection {
    pub const ALL: [Self; 17] = [
        Self::Omni,
        Self::Channel(0),
        Self::Channel(1),
        Self::Channel(2),
        Self::Channel(3),
        Self::Channel(4),
        Self::Channel(5),
        Self::Channel(6),
        Self::Channel(7),
        Self::Channel(8),
        Self::Channel(9),
        Self::Channel(10),
        Self::Channel(11),
        Self::Channel(12),
        Self::Channel(13),
        Self::Channel(14),
        Self::Channel(15),
    ];

    pub fn from_engine(channel: Option<u8>) -> Self {
        match channel {
            Some(channel) => Self::Channel(channel.min(15)),
            None => Self::Omni,
        }
    }

    pub fn to_engine(self) -> Option<u8> {
        match self {
            Self::Omni => None,
            Self::Channel(channel) => Some(channel.min(15)),
        }
    }
}

impl fmt::Display for MidiLaneChannelSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Omni => write!(f, "Omni"),
            Self::Channel(channel) => write!(f, "Ch {}", channel + 1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoVelocityKind {
    NoteVelocity,
    ReleaseVelocity,
}

impl fmt::Display for PianoVelocityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoteVelocity => write!(f, "Note Velocity"),
            Self::ReleaseVelocity => write!(f, "Release Velocity"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoScale {
    Major,
    NaturalMinor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
    HarmonicMinor,
    MelodicMinor,
    HarmonicMajor,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    Chromatic,
    WholeTone,
    Augmented,
    LydianDominant,
    Altered,
    BebopDominant,
    MajorBebop,
    DoubleHarmonic,
    Enigmatic,
    Gypsy,
    HalfDiminished,
    Hirajoshi,
    HungarianMinor,
    HungarianMajor,
    In,
    Insen,
    Istrian,
    Iwato,
    LocrianNatural6,
    LydianAugmented,
    LydianDiminished,
    MajorLocrian,
    NeapolitanMajor,
    NeapolitanMinor,
    OctatonicWholeHalf,
    OctatonicHalfWhole,
    Persian,
    PhrygianDominant,
    Prometheus,
    ScaleOfHarmonics,
    Tritone,
    TwoSemitoneTritone,
    UkrainianDorian,
    Yo,
}

impl PianoScale {
    pub const ALL: [Self; 47] = [
        Self::Major,
        Self::NaturalMinor,
        Self::Dorian,
        Self::Phrygian,
        Self::Lydian,
        Self::Mixolydian,
        Self::Locrian,
        Self::HarmonicMinor,
        Self::MelodicMinor,
        Self::HarmonicMajor,
        Self::MajorPentatonic,
        Self::MinorPentatonic,
        Self::Blues,
        Self::Chromatic,
        Self::WholeTone,
        Self::Augmented,
        Self::LydianDominant,
        Self::Altered,
        Self::BebopDominant,
        Self::MajorBebop,
        Self::DoubleHarmonic,
        Self::Enigmatic,
        Self::Gypsy,
        Self::HalfDiminished,
        Self::Hirajoshi,
        Self::HungarianMinor,
        Self::HungarianMajor,
        Self::In,
        Self::Insen,
        Self::Istrian,
        Self::Iwato,
        Self::LocrianNatural6,
        Self::LydianAugmented,
        Self::LydianDiminished,
        Self::MajorLocrian,
        Self::NeapolitanMajor,
        Self::NeapolitanMinor,
        Self::OctatonicWholeHalf,
        Self::OctatonicHalfWhole,
        Self::Persian,
        Self::PhrygianDominant,
        Self::Prometheus,
        Self::ScaleOfHarmonics,
        Self::Tritone,
        Self::TwoSemitoneTritone,
        Self::UkrainianDorian,
        Self::Yo,
    ];

    pub const fn intervals(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::NaturalMinor => &[0, 2, 3, 5, 7, 8, 10],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Self::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::Locrian => &[0, 1, 3, 5, 6, 8, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::MelodicMinor => &[0, 2, 3, 5, 7, 9, 11],
            Self::HarmonicMajor => &[0, 2, 4, 5, 7, 8, 11],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
            Self::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            Self::WholeTone => &[0, 2, 4, 6, 8, 10],
            Self::Augmented => &[0, 3, 4, 7, 8, 11],
            Self::LydianDominant => &[0, 2, 4, 6, 7, 9, 10],
            Self::Altered => &[0, 1, 3, 4, 6, 8, 10],
            Self::BebopDominant => &[0, 2, 4, 5, 7, 9, 10, 11],
            Self::MajorBebop => &[0, 2, 4, 5, 7, 8, 9, 11],
            Self::DoubleHarmonic => &[0, 1, 4, 5, 7, 8, 11],
            Self::Enigmatic => &[0, 1, 4, 6, 8, 10, 11],
            Self::Gypsy => &[0, 2, 3, 6, 7, 8, 10],
            Self::HalfDiminished => &[0, 2, 3, 5, 6, 8, 10],
            Self::Hirajoshi => &[0, 4, 6, 7, 11],
            Self::HungarianMinor => &[0, 2, 3, 6, 7, 8, 11],
            Self::HungarianMajor => &[0, 3, 4, 6, 7, 9, 10],
            Self::In => &[0, 1, 5, 7, 8],
            Self::Insen => &[0, 1, 5, 7, 10],
            Self::Istrian => &[0, 1, 3, 4, 6, 7],
            Self::Iwato => &[0, 1, 5, 6, 10],
            Self::LocrianNatural6 => &[0, 1, 3, 5, 6, 9, 10],
            Self::LydianAugmented => &[0, 2, 4, 6, 8, 9, 11],
            Self::LydianDiminished => &[0, 2, 3, 6, 7, 9, 11],
            Self::MajorLocrian => &[0, 2, 4, 5, 6, 8, 10],
            Self::NeapolitanMajor => &[0, 1, 3, 5, 7, 9, 11],
            Self::NeapolitanMinor => &[0, 1, 3, 5, 7, 8, 11],
            Self::OctatonicWholeHalf => &[0, 2, 3, 5, 6, 8, 9, 11],
            Self::OctatonicHalfWhole => &[0, 1, 3, 4, 6, 7, 9, 10],
            Self::Persian => &[0, 1, 4, 5, 6, 8, 11],
            Self::PhrygianDominant => &[0, 1, 4, 5, 7, 8, 10],
            Self::Prometheus => &[0, 2, 4, 6, 9, 10],
            Self::ScaleOfHarmonics => &[0, 3, 4, 5, 7, 9],
            Self::Tritone => &[0, 1, 4, 6, 7, 10],
            Self::TwoSemitoneTritone => &[0, 1, 2, 6, 7, 8],
            Self::UkrainianDorian => &[0, 2, 3, 6, 7, 9, 10],
            Self::Yo => &[0, 2, 5, 7, 9],
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Major => "Major",
            Self::NaturalMinor => "Natural Minor",
            Self::Dorian => "Dorian",
            Self::Phrygian => "Phrygian",
            Self::Lydian => "Lydian",
            Self::Mixolydian => "Mixolydian",
            Self::Locrian => "Locrian",
            Self::HarmonicMinor => "Harmonic Minor",
            Self::MelodicMinor => "Melodic Minor",
            Self::HarmonicMajor => "Harmonic Major",
            Self::MajorPentatonic => "Major Pentatonic",
            Self::MinorPentatonic => "Minor Pentatonic",
            Self::Blues => "Blues",
            Self::Chromatic => "Chromatic",
            Self::WholeTone => "Whole Tone",
            Self::Augmented => "Augmented",
            Self::LydianDominant => "Lydian Dominant",
            Self::Altered => "Altered",
            Self::BebopDominant => "Bebop Dominant",
            Self::MajorBebop => "Major Bebop",
            Self::DoubleHarmonic => "Double Harmonic",
            Self::Enigmatic => "Enigmatic",
            Self::Gypsy => "Gypsy",
            Self::HalfDiminished => "Half Diminished",
            Self::Hirajoshi => "Hirajoshi",
            Self::HungarianMinor => "Hungarian Minor",
            Self::HungarianMajor => "Hungarian Major",
            Self::In => "In",
            Self::Insen => "Insen",
            Self::Istrian => "Istrian",
            Self::Iwato => "Iwato",
            Self::LocrianNatural6 => "Locrian Natural 6",
            Self::LydianAugmented => "Lydian Augmented",
            Self::LydianDiminished => "Lydian Diminished",
            Self::MajorLocrian => "Major Locrian",
            Self::NeapolitanMajor => "Neapolitan Major",
            Self::NeapolitanMinor => "Neapolitan Minor",
            Self::OctatonicWholeHalf => "Octatonic Whole-Half",
            Self::OctatonicHalfWhole => "Octatonic Half-Whole",
            Self::Persian => "Persian",
            Self::PhrygianDominant => "Phrygian Dominant",
            Self::Prometheus => "Prometheus",
            Self::ScaleOfHarmonics => "Scale of Harmonics",
            Self::Tritone => "Tritone",
            Self::TwoSemitoneTritone => "Two-Semitone Tritone",
            Self::UkrainianDorian => "Ukrainian Dorian",
            Self::Yo => "Yo",
        }
    }

    pub fn from_label(label: &str) -> Option<Self> {
        let normalized = label
            .trim()
            .to_ascii_lowercase()
            .replace(['_', '-'], " ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        match normalized.as_str() {
            "ionian" => return Some(Self::Major),
            "minor" | "aeolian" => return Some(Self::NaturalMinor),
            "melodic minor ascending" => return Some(Self::MelodicMinor),
            "acoustic" => return Some(Self::LydianDominant),
            "super locrian" => return Some(Self::Altered),
            "hungarian gypsy" => return Some(Self::HungarianMinor),
            _ => {}
        }
        Self::ALL
            .into_iter()
            .find(|scale| scale.label().to_ascii_lowercase().replace(['_', '-'], " ") == normalized)
    }
}

impl fmt::Display for PianoScale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoScaleRoot {
    C,
    CSharp,
    D,
    DSharp,
    E,
    F,
    FSharp,
    G,
    GSharp,
    A,
    ASharp,
    B,
}

impl PianoScaleRoot {
    pub fn semitone(self) -> u8 {
        match self {
            PianoScaleRoot::C => 0,
            PianoScaleRoot::CSharp => 1,
            PianoScaleRoot::D => 2,
            PianoScaleRoot::DSharp => 3,
            PianoScaleRoot::E => 4,
            PianoScaleRoot::F => 5,
            PianoScaleRoot::FSharp => 6,
            PianoScaleRoot::G => 7,
            PianoScaleRoot::GSharp => 8,
            PianoScaleRoot::A => 9,
            PianoScaleRoot::ASharp => 10,
            PianoScaleRoot::B => 11,
        }
    }

    pub fn contains_pitch(self, pitch: u8, scale: PianoScale) -> bool {
        let relative = (pitch as i16 - self.semitone() as i16).rem_euclid(12) as u8;
        scale.intervals().contains(&relative)
    }

    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim() {
            "C" => Some(PianoScaleRoot::C),
            "C#" => Some(PianoScaleRoot::CSharp),
            "D" => Some(PianoScaleRoot::D),
            "D#" => Some(PianoScaleRoot::DSharp),
            "E" => Some(PianoScaleRoot::E),
            "F" => Some(PianoScaleRoot::F),
            "F#" => Some(PianoScaleRoot::FSharp),
            "G" => Some(PianoScaleRoot::G),
            "G#" => Some(PianoScaleRoot::GSharp),
            "A" => Some(PianoScaleRoot::A),
            "A#" => Some(PianoScaleRoot::ASharp),
            "B" => Some(PianoScaleRoot::B),
            _ => None,
        }
    }
}

impl fmt::Display for PianoScaleRoot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PianoScaleRoot::C => write!(f, "C"),
            PianoScaleRoot::CSharp => write!(f, "C#"),
            PianoScaleRoot::D => write!(f, "D"),
            PianoScaleRoot::DSharp => write!(f, "D#"),
            PianoScaleRoot::E => write!(f, "E"),
            PianoScaleRoot::F => write!(f, "F"),
            PianoScaleRoot::FSharp => write!(f, "F#"),
            PianoScaleRoot::G => write!(f, "G"),
            PianoScaleRoot::GSharp => write!(f, "G#"),
            PianoScaleRoot::A => write!(f, "A"),
            PianoScaleRoot::ASharp => write!(f, "A#"),
            PianoScaleRoot::B => write!(f, "B"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoChordKind {
    MajorTriad,
    MinorTriad,
    Dominant7,
    Major7,
    Minor7,
}

impl PianoChordKind {
    pub fn intervals(self) -> &'static [u8] {
        match self {
            PianoChordKind::MajorTriad => &[4, 7],
            PianoChordKind::MinorTriad => &[3, 7],
            PianoChordKind::Dominant7 => &[4, 7, 10],
            PianoChordKind::Major7 => &[4, 7, 11],
            PianoChordKind::Minor7 => &[3, 7, 10],
        }
    }
}

impl fmt::Display for PianoChordKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PianoChordKind::MajorTriad => write!(f, "Maj"),
            PianoChordKind::MinorTriad => write!(f, "Min"),
            PianoChordKind::Dominant7 => write!(f, "7"),
            PianoChordKind::Major7 => write!(f, "Maj7"),
            PianoChordKind::Minor7 => write!(f, "Min7"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PianoScaleChordSelection {
    Scale(PianoScale),
    Chord(PianoChordKind),
}

impl PianoScaleChordSelection {
    pub fn all() -> Vec<Self> {
        PianoScale::ALL
            .into_iter()
            .map(Self::Scale)
            .chain(
                [
                    PianoChordKind::MajorTriad,
                    PianoChordKind::MinorTriad,
                    PianoChordKind::Dominant7,
                    PianoChordKind::Major7,
                    PianoChordKind::Minor7,
                ]
                .into_iter()
                .map(Self::Chord),
            )
            .collect()
    }
}

impl fmt::Display for PianoScaleChordSelection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scale(scale) => scale.fmt(f),
            Self::Chord(chord) => chord.fmt(f),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportBitDepth {
    Int16,
    Int24,
    Int32,
    Float32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Wav,
    Flac,
    Mp3,
    Ogg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportNormalizeMode {
    Peak,
    Loudness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRenderMode {
    Mixdown,
    StemsPostFader,
    StemsPreFader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRange {
    Session,
    Loop,
    Punch,
    All,
}

impl fmt::Display for ExportNormalizeMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportNormalizeMode::Peak => write!(f, "Peak"),
            ExportNormalizeMode::Loudness => write!(f, "Loudness"),
        }
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportFormat::Wav => write!(f, "WAV"),
            ExportFormat::Flac => write!(f, "FLAC"),
            ExportFormat::Mp3 => write!(f, "MP3"),
            ExportFormat::Ogg => write!(f, "OGG"),
        }
    }
}

impl fmt::Display for ExportRenderMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportRenderMode::Mixdown => write!(f, "Mixdown"),
            ExportRenderMode::StemsPostFader => write!(f, "Stems (Post-Fader)"),
            ExportRenderMode::StemsPreFader => write!(f, "Stems (Pre-Fader)"),
        }
    }
}

impl fmt::Display for ExportRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportRange::Session => write!(f, "Session"),
            ExportRange::Loop => write!(f, "Loop"),
            ExportRange::Punch => write!(f, "Punch"),
            ExportRange::All => write!(f, "All"),
        }
    }
}

impl fmt::Display for ExportBitDepth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportBitDepth::Int16 => write!(f, "16-bit PCM"),
            ExportBitDepth::Int24 => write!(f, "24-bit PCM"),
            ExportBitDepth::Int32 => write!(f, "32-bit PCM"),
            ExportBitDepth::Float32 => write!(f, "32-bit float"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportDither {
    None,
    Rectangular,
    Triangular,
}

impl fmt::Display for ExportDither {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExportDither::None => write!(f, "None"),
            ExportDither::Rectangular => write!(f, "Rectangular"),
            ExportDither::Triangular => write!(f, "Triangular"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddTrackType {
    Track,
    Folder,
    MixOsc,
}

#[derive(Debug, Clone)]
pub enum AddTrack {
    Name(String),
    Count(usize),
    AudioIns(usize),
    AudioOuts(usize),
    MIDIIns(usize),
    MIDIOuts(usize),
    TemplateSelected(String),
    IsFolder(bool),
    TrackType(AddTrackType),
    MixerSelected(SocketAddr),
    MixersDiscovered(Vec<mixosc::DiscoveredMixer>),
    Submit,
}

#[derive(Debug, Clone)]
pub enum ApplyTemplate {
    TemplateSelected(String),
    Submit,
}

#[derive(Debug, Clone)]
pub struct DraggedClip {
    pub kind: Kind,
    pub index: usize,
    pub track_index: String,
    pub start: Point,
    pub end: Point,
    pub copy: bool,
}

impl DraggedClip {
    pub fn new(kind: Kind, index: usize, track_index: String) -> Self {
        Self {
            kind,
            index,
            track_index: track_index.clone(),
            start: Point::new(0.0, 0.0),
            end: Point::new(0.0, 0.0),
            copy: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ClipStretchRequest {
    pub track_idx: String,
    pub clip_idx: usize,
    pub clip_name: String,
    pub start: usize,
    pub original_start: usize,
    pub length: usize,
    pub offset: usize,
    pub input_channel: usize,
    pub muted: bool,
    pub fade_enabled: bool,
    pub fade_in_samples: usize,
    pub fade_out_samples: usize,
    pub stretch_ratio: f32,
}

pub type ClipStretchResult = (ClipStretchRequest, Result<(String, usize), String>);

#[derive(Debug, Clone)]
pub struct ClipPitchCorrectionRequest {
    pub track_idx: String,
    pub clip_idx: usize,
    pub clip_name: String,
    pub start: usize,
    pub source_name: String,
    pub source_offset: usize,
    pub source_length: usize,
    pub frame_likeness: f32,
    pub detector: maolan_engine::message::PitchCorrectionDetector,
}

#[derive(Debug, Clone)]
pub struct PreparedFreezeClip {
    pub clip_index: usize,
    pub preview_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MidiEditorViewMode {
    #[default]
    PianoRoll,
    DrumGrid,
}

impl fmt::Display for MidiEditorViewMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PianoRoll => write!(f, "Piano"),
            Self::DrumGrid => write!(f, "Drum"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Message {
    None,

    Request(Action),
    Response(Result<Action, String>),
    /// Unsolicited engine state report / event.
    EngineEvent(maolan_engine::message::Event),
    /// Typed answer to a `Request*`/`Get*` query.
    EngineQueryReply(maolan_engine::message::QueryReply),

    Show(Show),
    Cancel,

    AddTrack(AddTrack),
    ApplyTemplate(ApplyTemplate),
    SelectTrack(String),
    SelectTrackFromMixer(String),
    TrackFreezeToggle {
        track_name: String,
    },
    TrackFreezePrepared {
        track_name: String,
        prepared_clips: Vec<PreparedFreezeClip>,
        result: Result<(), String>,
    },
    TrackFreezeFlatten {
        track_name: String,
    },
    TrackToggleFolder {
        track_name: String,
    },
    TrackSetFolder {
        track_name: String,
        is_folder: bool,
    },
    TrackSetParent {
        track_name: String,
        parent_name: Option<String>,
    },
    TrackAddReturn(String),
    TrackAddSend(String),
    TrackMidiLearnArm {
        track_name: String,
        target: maolan_engine::message::TrackMidiLearnTarget,
    },
    TrackMidiLearnClear {
        track_name: String,
        target: maolan_engine::message::TrackMidiLearnTarget,
    },
    GlobalMidiLearnArm {
        target: maolan_engine::message::GlobalMidiLearnTarget,
    },
    GlobalMidiLearnClear {
        target: maolan_engine::message::GlobalMidiLearnTarget,
    },
    SessionMidiLearnArm {
        target: maolan_engine::message::SessionMidiLearnTarget,
    },
    SessionMidiLearnClear {
        target: maolan_engine::message::SessionMidiLearnTarget,
    },
    TrackAutomationCycleMode {
        track_name: String,
    },
    TrackAutomationToggleLane {
        track_name: String,
        target: TrackAutomationTarget,
    },
    TrackAutomationAddPluginLanes {
        track_name: String,
        plugin_id: String,
        format: String,
    },
    TrackAutomationLaneInsertPoints {
        track_name: String,
        target: TrackAutomationTarget,
        points: Vec<crate::state::TrackAutomationPoint>,
    },
    TrackAutomationLaneDeletePoint {
        track_name: String,
        target: TrackAutomationTarget,
        sample: usize,
    },
    MarkerNameInput(String),
    MarkerNameConfirm,
    MarkerNameDelete,
    MarkerNameCancel,
    MarkerLaneCreate {
        sample: usize,
    },
    MarkerLaneCreateAtPlayhead,
    MarkerLaneEdit {
        marker_index: usize,
    },
    SelectClip {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    RemoveSelectedTracks,
    RemoveSelected,
    Remove,
    DeselectClips,
    DeselectAll,

    ConnectionViewSelectTrack(String),
    ConnectionViewSelectConnection(usize),
    ConnectionViewDeselectAll,
    ConnectionPositionsChanged,

    SaveFolderSelected(Option<PathBuf>),
    OpenFolderSelected(Option<PathBuf>),
    LoadSessionPath(PathBuf),
    RecoverAutosaveSnapshot,
    RecoverAutosaveIgnore,
    OpenExporter,
    GenerateAudioModelSelected(GenerateAudioModelOption),
    GenerateAudioAceStepLmSelected(GenerateAudioAceStepLmOption),
    GenerateAudioPromptAction(text_editor::Action),

    GenerateAudioTagsInput(String),
    GenerateAudioBackendSelected(BurnBackendOption),
    GenerateAudioKeyRootChanged(NoteName),
    GenerateAudioKeyModeChanged(KeyMode),

    GenerateAudioCfgScaleInput(String),
    GenerateAudioStepsInput(usize),
    GenerateAudioSecondsTotalInput(usize),
    GenerateAudioSubmit,
    GenerateAudioProgress {
        progress: f32,
        operation: Option<String>,
    },
    GenerateAudioCancel,
    GenerateAudioFinished(Result<String, String>),
    GenerateMidiModelSelected(GenerateMidiModelOption),
    GenerateMidiPromptAction(text_editor::Action),
    GenerateMidiBackendSelected(BurnBackendOption),
    GenerateMidiKeyRootChanged(NoteName),
    GenerateMidiKeyModeChanged(KeyMode),
    GenerateMidiBpmInput(String),
    GenerateMidiTimeSignatureNumInput(String),
    GenerateMidiTimeSignatureDenomInput(String),
    GenerateMidiLengthSecondsInput(String),
    GenerateMidiMaxTokensInput(String),
    GenerateMidiTopPInput(String),
    GenerateMidiSeedInput(String),
    GenerateMidiSubmit,
    GenerateMidiProgress {
        progress: f32,
        operation: Option<String>,
    },
    GenerateMidiCancel,
    GenerateMidiFinished(Result<String, String>),
    MidiLearnMappingsPanelToggle,
    MidiLearnMappingsReportRequest,
    MidiLearnMappingsExportRequest,
    MidiLearnMappingsImportRequest,
    MidiLearnMappingsClearAllRequest,
    ExportSampleRateSelected(u32),
    ExportFormatWavToggled(bool),
    ExportFormatFlacToggled(bool),
    ExportFormatMp3Toggled(bool),
    ExportFormatOggToggled(bool),
    ExportRenderModeSelected(ExportRenderMode),
    ExportRangeSelected(ExportRange),
    ExportHwOutPortToggled(usize, bool),
    ExportStemTrackToggled(String, bool),
    ExportRealtimeFallbackToggled(bool),
    ExportBitDepthSelected(ExportBitDepth),
    ExportDitherSelected(ExportDither),
    ExportNormalizeToggled(bool),
    ExportNormalizeModeSelected(ExportNormalizeMode),
    ExportNormalizeDbfsInput(String),
    ExportNormalizeLufsInput(String),
    ExportNormalizeDbtpInput(String),
    ExportNormalizeLimiterToggled(bool),
    ExportMasterLimiterToggled(bool),
    ExportMasterLimiterCeilingInput(String),
    ExportSettingsConfirm,
    ExportFileSelected(Option<PathBuf>),
    ExportProgress {
        progress: f32,
        operation: Option<String>,
    },
    PreferencesSampleRateSelected(u32),
    PreferencesSnapModeSelected(SnapMode),
    PreferencesMidiSnapModeSelected(SnapMode),
    PreferencesBitDepthSelected(usize),
    PreferencesOscEnabledToggled(bool),
    PreferencesMidiTimecodeModeSelected(Option<bool>),
    PreferencesMidiClockModeSelected(Option<bool>),
    PreferencesMidiTimecodeFrameRateSelected(FrameRate),
    PreferencesMidiTimecodeOffsetChanged(String),
    PreferencesOutputDeviceSelected(PreferencesDeviceOption),
    PreferencesInputDeviceSelected(PreferencesDeviceOption),
    PreferencesSave,
    SessionMetadataAuthorInput(String),
    SessionMetadataAlbumInput(String),
    SessionMetadataYearInput(String),
    SessionMetadataTrackNumberInput(String),
    SessionMetadataGenreInput(String),
    SessionMetadataSave,

    TrackResizeStart(String),
    TrackResizeHover(String, bool),
    TrackLaneResizeStart {
        track_name: String,
        divider: usize,
    },
    TrackLaneDividerReset {
        track_name: String,
        divider: usize,
    },
    ShortcutsHint(Option<String>),
    ShortcutEditStart(ShortcutAction),
    ShortcutCaptured(ShortcutBinding),
    ClipResizeHandleHover {
        kind: Kind,
        track_idx: String,
        clip_idx: usize,
        is_right_side: bool,
        hovered: bool,
    },
    TracksResizeStart,
    MixerResizeStart,
    MixerLevelEditStart(String),
    MixerLevelEditInput(String),
    MixerLevelEditCommit,
    ClipResizeStart(Kind, String, usize, bool),
    FadeResizeStart {
        kind: Kind,
        track_idx: String,
        clip_idx: usize,
        is_fade_out: bool,
    },

    ClipDrag(DraggedClip),
    HandleClipZones(Vec<(Id, Rectangle)>),
    HandleClipPreviewZones(Vec<(Id, Rectangle)>),
    TrackDrag {
        index: usize,
        position: Point,
    },
    TrackDropped(Point, Rectangle),
    TrackContextMenuHover {
        track_name: String,
        position: Point,
    },
    TrackContextMenuSubmenuOpen(crate::state::TrackContextSubmenu),
    TrackContextMenuSubmenuClose,
    HandleTrackZones(Vec<(Id, Rectangle)>),
    HandleTrackPreviewZones {
        track_name: String,
        zones: Vec<(Id, Rectangle)>,
    },
    TrackDragCanceled,

    MouseMoved(mouse::Event),
    EditorMouseMoved(Point),
    EditorScrollXChanged(f32),
    /// Absolute horizontal content offset in pixels, reported by the synced
    /// timeline scrollables (editor, ruler, tempo). Converted to the shared
    /// scroll origin via `timeline_scroll_origin_samples`, so every
    /// scrollable scrolls to the same content position.
    EditorScrollXPixels(f32),
    EditorScrollYChanged(f32),
    MixerScrollXChanged(f32),
    MousePressed(mouse::Button),
    MouseReleased,

    ShiftPressed,
    CtrlPressed,
    ControlPressed,
    AltPressed,
    ShiftReleased,
    CtrlReleased,
    ControlReleased,
    AltReleased,
    SelectAll,

    WindowResized(Size),
    WindowCloseRequested,
    EscapePressed,
    ConfirmCloseSave,
    ConfirmCloseDiscard,
    ConfirmCloseCancel,
    PlaybackTick,
    MeterPollTick,
    AutosaveSnapshotTick,
    RecordingPreviewTick,
    RecordingPreviewPeaksTick,
    ToggleTransport,
    ZoomSliderChanged(f32),
    ConnectionsZoomIn,
    ConnectionsZoomOut,
    ConnectionsZoomReset,
    TimelineZoomByScroll(f32),
    PianoTimelineZoomByScroll(f32),
    PianoZoomXChanged(f32),
    PianoZoomYChanged(f32),
    PianoScrollChanged {
        x: f32,
        y: f32,
    },
    PianoScrollXChanged(f32),
    PianoScrollYChanged(f32),
    PianoSysExScrollYChanged(f32),
    TracksResizeHover(bool),
    TracksFilterInput(String),
    MixerResizeHover(bool),

    OpenFileImporter,
    DeleteUnusedSessionMediaFiles,
    CollectToSession,
    ImportFilesSelected(Option<Vec<std::path::PathBuf>>),
    ImportProgress {
        file_index: usize,
        total_files: usize,
        file_progress: f32,
        filename: String,
        operation: Option<String>,
    },
    ImportFinished {
        total_files: usize,
        failed_files: Vec<String>,
    },
    ImportPreparedAudioPeaks {
        track_name: String,
        clip_name: String,
        start: usize,
        length: usize,
        offset: usize,
        peaks: crate::state::ClipPeaks,
    },
    ClipOpenPitchCorrectionProgress {
        clip_name: String,
        progress: f32,
        operation: Option<String>,
    },
    TrackTemplatesLoaded(Vec<String>, Vec<String>),
    #[cfg(any(
        target_os = "linux",
        target_os = "windows",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "macos"
    ))]
    PreferencesDevicesLoaded {
        #[cfg(unix)]
        output_devices: Vec<AudioDeviceOption>,
        #[cfg(unix)]
        input_devices: Vec<AudioDeviceOption>,
        #[cfg(target_os = "windows")]
        output_devices: Vec<String>,
        #[cfg(target_os = "windows")]
        input_devices: Vec<String>,
    },
    DrainAudioPeakUpdates,
    TransportPlay,
    TransportPause,
    TransportStop,
    TransportPanic,
    JumpToStart,
    JumpToEnd,
    TransportRecordToggle,
    ToggleLoop,
    SetLoopRange(Option<(usize, usize)>),
    SetSessionRange(Option<(usize, usize)>),
    TogglePunch,
    SetPunchRange(Option<(usize, usize)>),
    SetClipSnapTargets(Vec<crate::state::ClipId>),
    ToggleMetronome,
    TempoAdjust(f32),
    TempoPointAdd(usize),
    TempoPointSelect {
        sample: usize,
        additive: bool,
    },
    TempoPointsMove {
        from_samples: Vec<usize>,
        to_samples: Vec<usize>,
    },
    TempoSelectionDuplicate,
    TempoSelectionResetToPrevious,
    TempoSelectionDelete,
    TimeSignaturePointAdd(usize),
    TimeSignaturePointSelect {
        sample: usize,
        additive: bool,
    },
    TimeSignaturePointsMove {
        from_samples: Vec<usize>,
        to_samples: Vec<usize>,
    },
    TimeSignatureSelectionDuplicate,
    TimeSignatureSelectionResetToPrevious,
    TimeSignatureSelectionDelete,
    ClearTimingPointSelection,
    TimeSignatureNumeratorAdjust(i8),
    TimeSignatureDenominatorAdjust(i8),
    TempoInputChanged(String),
    TempoInputCommit,
    TapTempo,
    TimeSignatureNumeratorInputChanged(String),
    TimeSignatureDenominatorInputChanged(String),
    TimeSignatureInputCommit,
    SetSnapMode(SnapMode),
    SetMidiSnapMode(SnapMode),
    ToggleStepRecording,
    StepRecordNote {
        device: String,
        channel: u8,
        pitch: u8,
        velocity: u8,
    },
    RecordFolderSelected(Option<PathBuf>),

    SendMessageFinished(Result<(), String>),
    SessionRestoreSendFinished(Result<(), String>),

    Workspace,
    Connections,
    Mixer,
    MixOSC,
    Session,
    ToggleMixerVisibility,
    ToggleTracksVisibility,
    ToggleEditorVisibility,
    ToggleToolbarVisibility,
    ToggleLogVisibility,
    ToggleWaveformLogScale,
    ToggleShortcutsPane,
    ToggleModulatorsPane,
    ToggleClipsPane,
    ToggleIoDelay,
    AddIoDelayMeasurement,
    ToggleSelectedPluginBypass,
    ModulatorAdd,
    ModulatorRemove(usize),
    ModulatorSelect(Option<usize>),
    ModulatorToggleTarget {
        id: usize,
        target: crate::state::ModulatorTarget,
    },
    ModulatorToggleSelectedTarget {
        target: crate::state::ModulatorTarget,
    },
    ModulatorUpdate {
        id: usize,
        change: ModulatorChange,
    },
    ModulatorTargetShow {
        modulator_id: usize,
        track_name: String,
        target: TrackAutomationTarget,
    },
    ModulatorTargetMinInput(String),
    ModulatorTargetMaxInput(String),
    ModulatorTargetConfirm,
    ModulatorTargetCancel,
    ModulatorTargetRemove {
        modulator_id: usize,
        track_name: String,
        target: TrackAutomationTarget,
    },
    ToggleCutIndicator,
    AudioEditor(maolan_editor::app::Message),
    HwMixer(mixosc::app::Message),
    LogViewAction(text_editor::Action),
    SessionViewConnectionsOpen(String),
    SessionViewConnectionsClose,
    EditorConnectionsOpen(String),
    EditorConnectionsClose,
    OpenJackConnections,
    CloseJackConnections,
    JackPortClick {
        port: String,
        is_output: bool,
    },
    JackDisconnect {
        source: String,
        destination: String,
    },
    OpenHwPorts {
        input: bool,
    },
    OpenAudioEditor {
        track_idx: String,
        clip_idx: usize,
    },
    TrackToggleDiskMonitor {
        track_name: String,
    },
    TrackToggleInputMonitor {
        track_name: String,
    },
    TrackToggleMidiDiskMonitor {
        track_name: String,
    },
    TrackToggleMidiInputMonitor {
        track_name: String,
    },
    AudioEditorBufferLoaded {
        track_idx: String,
        clip_idx: usize,
        result: Result<maolan_editor::app::AudioBuffer, String>,
    },
    OpenClipPlugins {
        track_idx: String,
        clip_idx: usize,
    },
    ClipConnectPlugin {
        from_node: maolan_engine::message::PluginGraphNode,
        from_port: usize,
        to_node: maolan_engine::message::PluginGraphNode,
        to_port: usize,
        kind: maolan_engine::kind::Kind,
    },
    ClipConnectPlugins(Vec<maolan_engine::message::PluginGraphConnection>),
    OpenMidiPiano {
        track_idx: String,
        clip_idx: usize,
    },
    MidiClipPreviewLoaded {
        track_idx: String,
        clip_idx: usize,
        clip_name: String,
        notes: Vec<crate::state::PianoNote>,
    },
    PianoKeyPressed(u8, u8),
    PianoKeyReleased(u8),
    PianoKeyHover(Option<(u8, u8)>),
    PianoNoteClick {
        note_index: usize,
        position: Point,
    },
    PianoNotesDrag {
        position: Point,
        note_index: Option<usize>,
    },
    PianoNotesEndDrag,
    PitchCorrectionPointClick {
        point_index: usize,
        position: Point,
    },
    PitchCorrectionSnapToNearest {
        point_index: usize,
    },
    PitchCorrectionPointsDrag {
        position: Point,
    },
    PitchCorrectionPointsEndDrag,
    PitchCorrectionSelectRectStart {
        position: Point,
    },
    PitchCorrectionSelectRectDrag {
        position: Point,
    },
    PitchCorrectionSelectRectEnd,
    PitchCorrectionClearSelection,
    PitchCorrectionFrameLikenessChanged(f32),
    PitchCorrectionInertiaChanged(u16),
    PitchCorrectionFormantCompensationChanged(bool),
    PitchCorrectionDetectorChanged(maolan_engine::message::PitchCorrectionDetector),
    PitchCorrectionModeChanged(maolan_engine::message::PitchCorrectionMode),
    ClipPitchCorrectionResynthFinished {
        track_idx: String,
        clip_index: usize,
        clip_name: String,
        clip_start: usize,
        result: Result<(String, usize), String>,
    },
    PianoNoteResizeStart {
        note_index: usize,
        position: Point,
        resize_start: bool,
    },
    PianoNoteResizeDrag {
        position: Point,
    },
    PianoNoteResizeEnd,
    PianoSelectRectStart {
        position: Point,
    },
    PianoSelectRectDrag {
        position: Point,
    },
    PianoSelectRectEnd,
    PianoCreateNoteStart {
        position: Point,
        repeat: bool,
    },
    PianoCreateNoteDrag {
        position: Point,
    },
    PianoCreateNoteEnd {
        position: Point,
    },
    PianoAdjustVelocity {
        note_index: usize,
        delta: i8,
    },
    PianoSetVelocity {
        note_index: usize,
        velocity: u8,
    },
    PianoAdjustController {
        controller_index: usize,
        delta: i8,
    },
    PianoSetControllerValue {
        controller_index: usize,
        value: u8,
    },
    PianoInsertControllers {
        controllers: Vec<PianoControllerEditData>,
    },
    PianoSysExSelect(Option<usize>),
    PianoSysExOpenEditor(Option<usize>),
    PianoSysExCloseEditor,
    PianoSysExHexInput(String),
    PianoSysExAdd,
    PianoSysExUpdate,
    PianoSysExDelete,
    PianoSysExMove {
        index: usize,
        sample: usize,
    },
    DrumNoteSelected(usize),
    DrumNoteDragHover {
        note_index: Option<usize>,
    },
    DrumNoteDragEnd,
    DrumNoteCreate {
        start_sample: usize,
        end_sample: usize,
        pitch: u8,
        repeat: bool,
    },
    DrumNoteDelete(usize),
    DrumNoteMove {
        note_index: usize,
        delta_samples: i64,
        target_pitch: u8,
    },
    DrumSelectRectStart {
        position: maolan_widgets::iced::Point,
    },
    DrumSelectRectDrag {
        position: maolan_widgets::iced::Point,
    },
    DrumSelectRectEnd,
    PianoControllerLaneSelected(PianoControllerLane),
    PianoControllerLaneFullHeightToggled,
    MidiEditorViewModeSelected(MidiEditorViewMode),
    PianoControllerKindSelected(u8),
    TrackMidiLaneChannelSelected {
        track_name: String,
        lane: usize,
        channel: MidiLaneChannelSelection,
    },
    TrackSetupToggle(String),
    TrackMidiSetupChannelSelected {
        track_name: String,
        channel: MidiLaneChannelSelection,
    },
    MpeConfigShow {
        track_name: String,
    },
    MpeConfigSetZone {
        track_name: String,
        manager_channel: u8,
        member_count: u8,
    },
    MpeConfigSetPitchBendSensitivity {
        track_name: String,
        channel: u8,
        semitones: u8,
    },
    PianoVelocityKindSelected(PianoVelocityKind),
    PianoRpnKindSelected(PianoRpnKind),
    PianoNrpnKindSelected(PianoNrpnKind),
    PianoScaleSelectedNotes,
    PianoScaleRootSelected(PianoScaleRoot),
    PianoScaleSelected(PianoScale),
    PianoHideOutOfScale(bool),
    PianoShowNoteNames(bool),
    PianoChordSelectedNotes,
    PianoScaleChordSelected(PianoScaleChordSelection),
    PianoLegatoSelectedNotes,
    PianoVelocityShapeSelectedNotes,
    PianoVelocityShapeAmountChanged(f32),
    PianoQuantizeSelectedNotes,
    PianoHumanizeSelectedNotes,
    PianoGrooveSelectedNotes,
    PianoHumanizeTimeAmountChanged(f32),
    PianoHumanizeVelocityAmountChanged(f32),
    PianoGrooveAmountChanged(f32),
    PianoDeleteSelectedNotes,
    PianoDeleteNotes {
        note_indices: Vec<usize>,
    },
    PianoDeleteControllers {
        controller_indices: Vec<usize>,
    },
    PianoSetMpeValue {
        note_index: usize,
        lane: PianoControllerLane,
        point_index: usize,
        value: u16,
    },
    PianoInsertMpePoints {
        note_index: usize,
        lane: PianoControllerLane,
        points: Vec<MpeExpressionPoint>,
    },
    PianoDeleteMpePoints {
        note_index: usize,
        lane: PianoControllerLane,
        point_indices: Vec<usize>,
    },
    #[cfg(unix)]
    RefreshLv2Plugins,
    #[cfg(unix)]
    SelectLv2Plugin(String),
    #[cfg(unix)]
    OpenLv2PluginUi {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
    },
    RefreshVst3Plugins,
    SelectVst3Plugin(String),
    #[cfg(target_os = "macos")]
    RefreshAuPlugins,
    #[cfg(target_os = "macos")]
    SelectAuPlugin(String),
    #[cfg(target_os = "macos")]
    OpenAuPluginUi {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        plugin_id: String,
    },
    RefreshClapPlugins,
    SelectClapPlugin(String),
    FilterPluginList(String),
    LoadSelectedPlugins,
    PluginGraphControllerMenuOpen {
        track_name: String,
        instance_id: usize,
        position: maolan_widgets::iced::Point,
    },
    PluginGraphControllerMenuClose,
    PluginGraphControllerMenuHover(Option<usize>),
    PluginGraphShowController {
        track_name: String,
        instance_id: usize,
        param_id: u32,
        name: String,
        value: f32,
        min: f32,
        max: f32,
    },
    PluginGraphHideController {
        track_name: String,
        instance_id: usize,
        param_id: u32,
    },
    RequestBatch(Vec<maolan_engine::message::Action>),
    ShowClapPluginUi {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        plugin_id: String,
    },
    OpenVst3PluginUi {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        plugin_id: String,
    },
    OpenGenericPluginUi {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        format: String,
        plugin_id: String,
    },
    GenericPluginParameterChanged {
        track_name: String,
        clip_idx: Option<usize>,
        instance_id: usize,
        format: String,
        param_id: u32,
        value: f64,
    },

    #[cfg(unix)]
    HWSelected(AudioDeviceOption),
    #[cfg(not(unix))]
    HWSelected(String),
    #[cfg(unix)]
    HWInputSelected(AudioDeviceOption),
    #[cfg(target_os = "windows")]
    HWInputSelected(String),
    HWBackendSelected(AudioBackendOption),
    HWExclusiveToggled(bool),
    #[cfg(any(unix, target_os = "windows"))]
    HWBitsChanged(usize),
    HWSampleRateChanged(i32),
    HWPeriodFramesChanged(usize),
    HWNPeriodsChanged(usize),
    HWSyncModeToggled(bool),

    ClipGrooveShow {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    ClipGrooveToggleSelected,
    ClipGrooveImport,
    ClipGrooveLibrarySelected(std::path::PathBuf),
    ClipGrooveImported(Option<Result<maolan_engine::groove::GrooveSettings, String>>),
    ClipGrooveChanged(Option<maolan_engine::groove::GrooveSettings>),
    ClipGrooveClose,
    ClipRenameShow {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    ClipRenameInput(String),
    ClipRenameConfirm,
    ClipRenameCancel,

    ClipToggleFade {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    ClipSetMuted {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
        muted: bool,
    },
    ClipReverse {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    ClipConvertVocal {
        track_idx: String,
        clip_idx: usize,
        direction: VocalConversionDirection,
    },
    ClipVocalConversionCancel,
    ClipVocalConversionProgress {
        clip_name: String,
        progress: f32,
        operation: Option<String>,
    },
    ClipVocalConversionFinished {
        track_idx: String,
        clip_index: usize,
        clip_name: String,
        clip_start: usize,
        direction: VocalConversionDirection,
        result: Result<(String, usize), String>,
    },
    ClipAssignToSessionSlot {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    GroupSelectedClips,
    UngroupClip {
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    },
    ClipStretchFinished {
        results: Vec<ClipStretchResult>,
    },
    ClipOpenPitchCorrection {
        track_idx: String,
        clip_idx: usize,
    },
    ClipExportPitchCorrectionMidi {
        track_idx: String,
        clip_idx: usize,
    },
    ClipPitchCorrectionMidiFileSelected {
        track_idx: String,
        clip_idx: usize,
        path: Option<PathBuf>,
    },
    ClipOpenPitchCorrectionFinished {
        request: ClipPitchCorrectionRequest,
        result: Result<crate::state::PitchCorrectionData, String>,
    },
    TrackRenameShow(String),
    TrackRenameInput(String),
    TrackRenameConfirm,
    TrackRenameCancel,
    TrackTemplateSaveShow(String),
    TrackTemplateSaveInput(String),
    TrackTemplateSaveConfirm,
    TrackTemplateSaveCancel,
    TrackContextMenuToggle(String),

    TemplateSaveInput(String),
    TemplateSaveConfirm,
    TemplateSaveCancel,

    NewSession,
    NewFromTemplate(String),
    BranchInput(String),
    BranchCreate(String),
    BranchSwitch(String),
    BranchMerge(String),
    BranchResetHard(String),
    BranchCopyTrack {
        branch: String,
        track_name: String,
    },

    AddTrackFromTemplate {
        name: String,
        template: String,
        audio_ins: usize,
        midi_ins: usize,
        audio_outs: usize,
        midi_outs: usize,
    },
    AddFolderFromTemplate {
        name: String,
        template: String,
    },
    ApplyTrackTemplate {
        track_name: String,
        template: String,
    },
    ApplyFolderTemplate {
        track_name: String,
        template: String,
    },

    Undo,
    Redo,
    OpenUrl(String),
    TrackColorChanged {
        track_name: String,
        color: Option<maolan_widgets::iced::Color>,
    },
    TrackColorClear(String),

    SessionSlotPressed {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotReleased {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotSetPlayStopIcon {
        track_name: String,
        scene_index: usize,
        icon: Option<bool>,
    },
    SessionSlotRightClick {
        track_name: String,
        scene_index: usize,
        point: Point,
    },
    SessionSlotContextMenuHover {
        track_name: String,
        scene_index: usize,
        position: Point,
    },
    SessionScenePressed(usize),
    SessionSceneReleased(usize),
    SessionSceneRightClick {
        scene_index: usize,
        point: Point,
    },
    SessionSceneContextMenuHover {
        scene_index: usize,
        position: Point,
    },
    SessionSceneContextMenuHide,
    SessionSceneRenameShow(usize),
    SessionSceneRenameInput(String),
    SessionSceneRenameConfirm,
    SessionSceneRenameCancel,
    SessionSceneRemove(usize),
    SessionSceneSetColor {
        scene_index: usize,
        color: maolan_widgets::iced::Color,
    },
    SessionSceneClearColor(usize),
    SessionSceneSetTempo {
        scene_index: usize,
        bpm: Option<f32>,
    },
    SessionSceneSetLaunchQuantization {
        scene_index: usize,
        quantization: crate::state::LaunchQuantization,
    },
    SessionSceneAdd,
    SessionStopTrackPressed(String),
    SessionStopAllPressed,
    SessionSlotDrag {
        from: (String, usize),
        to: (String, usize),
    },
    SessionSlotDragStart {
        track_name: String,
        scene_index: usize,
        position: Point,
    },
    SessionClipDragStart {
        source_track_name: Option<String>,
        clip_id: String,
        kind: maolan_engine::kind::Kind,
    },
    SessionClipDropped {
        point: Point,
    },
    SessionClipHandleZones(Vec<(Id, Rectangle)>),
    PaneClipDragStart {
        source_track_name: Option<String>,
        clip_id: String,
        kind: maolan_engine::kind::Kind,
    },
    PaneClipDropped {
        point: Point,
    },
    HandlePaneClipDropZones(Vec<(Id, Rectangle)>),
    SessionSlotDropped {
        track_name: String,
        scene_index: usize,
        point: Point,
        rect: Rectangle,
    },
    SessionSlotHandleZones(Vec<(Id, Rectangle)>),
    SessionSlotDoubleClick {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotClearRef {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotDuplicate {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotCopyToArrangement {
        track_name: String,
        scene_index: usize,
    },
    SessionSlotRecord {
        track_name: String,
        scene_index: usize,
    },
    SessionViewScrollChanged {
        x: f32,
        y: f32,
    },
    SessionSlotSelect {
        track_name: String,
        scene_index: usize,
        additive: bool,
    },
    SessionSceneSelect(usize),
    SessionNavMove {
        delta_x: i32,
        delta_y: i32,
    },
    SessionNavLaunch,
    SessionNavStopAll,
    SessionImportArrangement,
    SessionRecordToArrangement,
    WorkspaceSessionSlotDropped,
}

#[derive(Debug, Clone)]
pub struct PianoControllerEditData {
    pub sample: usize,
    pub controller: u8,
    pub value: u8,
    pub channel: u8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_sample_rounds_to_nearest_interval_when_enabled() {
        let snapped = SnapMode::Beat.snap_sample(740.0, 480.0, 1920.0);
        assert_eq!(snapped, 960.0);
    }

    #[test]
    fn snap_sample_leaves_position_when_snap_disabled() {
        let snapped = SnapMode::NoSnap.snap_sample(740.0, 480.0, 1920.0);
        assert_eq!(snapped, 740.0);
    }

    #[test]
    fn snap_mode_interval_samples_bar() {
        assert_eq!(SnapMode::Bar.interval_samples(480.0, 1920.0), 1920.0);
    }

    #[test]
    fn snap_mode_interval_samples_half() {
        assert_eq!(SnapMode::BarHalf.interval_samples(480.0, 1920.0), 960.0);
    }

    #[test]
    fn snap_mode_interval_samples_beat() {
        assert_eq!(SnapMode::Beat.interval_samples(480.0, 1920.0), 480.0);
    }

    #[test]
    fn snap_mode_interval_samples_eighth() {
        assert_eq!(SnapMode::Eighth.interval_samples(480.0, 1920.0), 240.0);
    }

    #[test]
    fn snap_mode_interval_samples_sixteenth() {
        assert_eq!(SnapMode::Sixteenth.interval_samples(480.0, 1920.0), 120.0);
    }

    #[test]
    fn snap_mode_interval_samples_no_snap() {
        assert_eq!(SnapMode::NoSnap.interval_samples(480.0, 1920.0), 1.0);
    }

    #[test]
    fn snap_mode_interval_samples_clips() {
        assert_eq!(SnapMode::Clips.interval_samples(480.0, 1920.0), 1.0);
    }

    #[test]
    fn snap_sample_drag_positive_delta() {
        let result = SnapMode::Beat.snap_sample_drag(740.0, 10.0, 480.0, 1920.0);
        assert_eq!(result, 480.0);
    }

    #[test]
    fn snap_sample_drag_negative_delta() {
        let result = SnapMode::Beat.snap_sample_drag(740.0, -10.0, 480.0, 1920.0);
        assert_eq!(result, 960.0);
    }

    #[test]
    fn snap_sample_bar_vs_beat_produces_different_results() {
        let beat_snapped = SnapMode::Beat.snap_sample(30_000.0, 24_000.0, 96_000.0);
        let bar_snapped = SnapMode::Bar.snap_sample(30_000.0, 24_000.0, 96_000.0);

        assert_eq!(beat_snapped, 24_000.0);

        assert_eq!(bar_snapped, 0.0);
    }

    #[test]
    fn snap_sample_sixteenth_snaps_to_grid() {
        let snapped = SnapMode::Sixteenth.snap_sample(7_000.0, 24_000.0, 96_000.0);

        assert_eq!(snapped, 6_000.0);
    }

    #[test]
    fn midi_lane_channel_selection_from_engine_some() {
        assert_eq!(
            MidiLaneChannelSelection::from_engine(Some(5)),
            MidiLaneChannelSelection::Channel(5)
        );
    }

    #[test]
    fn midi_lane_channel_selection_from_engine_none() {
        assert_eq!(
            MidiLaneChannelSelection::from_engine(None),
            MidiLaneChannelSelection::Omni
        );
    }

    #[test]
    fn midi_lane_channel_selection_to_engine_omni() {
        assert_eq!(MidiLaneChannelSelection::Omni.to_engine(), None);
    }

    #[test]
    fn midi_lane_channel_selection_to_engine_channel() {
        assert_eq!(MidiLaneChannelSelection::Channel(7).to_engine(), Some(7));
    }

    #[test]
    fn midi_lane_channel_selection_to_engine_clamps() {
        assert_eq!(MidiLaneChannelSelection::Channel(20).to_engine(), Some(15));
    }

    #[test]
    fn burn_backend_option_as_ipc_str() {
        assert_eq!(BurnBackendOption::Cpu.as_ipc_str(), "cpu");
        assert_eq!(BurnBackendOption::Vulkan.as_ipc_str(), "vulkan");
    }

    #[test]
    fn snap_mode_display() {
        assert_eq!(format!("{}", SnapMode::NoSnap), "No Snap");
        assert_eq!(format!("{}", SnapMode::Bar), "Bar");
        assert_eq!(format!("{}", SnapMode::BarHalf), "Half");
        assert_eq!(format!("{}", SnapMode::Beat), "Beat");
        assert_eq!(format!("{}", SnapMode::Eighth), "1/8");
        assert_eq!(format!("{}", SnapMode::Sixteenth), "1/16");
    }

    #[test]
    fn track_automation_mode_display() {
        assert_eq!(format!("{}", TrackAutomationMode::Read), "Read");
        assert_eq!(format!("{}", TrackAutomationMode::Touch), "Touch");
        assert_eq!(format!("{}", TrackAutomationMode::Latch), "Latch");
        assert_eq!(format!("{}", TrackAutomationMode::Write), "Write");
    }

    #[test]
    fn piano_scale_root_semitone() {
        assert_eq!(PianoScaleRoot::C.semitone(), 0);
        assert_eq!(PianoScaleRoot::CSharp.semitone(), 1);
        assert_eq!(PianoScaleRoot::D.semitone(), 2);
        assert_eq!(PianoScaleRoot::A.semitone(), 9);
        assert_eq!(PianoScaleRoot::B.semitone(), 11);
    }

    #[test]
    fn piano_scale_contains_pitch_uses_root_and_scale() {
        assert!(PianoScaleRoot::C.contains_pitch(60, PianoScale::Major));
        assert!(!PianoScaleRoot::C.contains_pitch(61, PianoScale::Major));
        assert!(PianoScaleRoot::D.contains_pitch(61, PianoScale::Major));
        assert!(PianoScaleRoot::C.contains_pitch(63, PianoScale::NaturalMinor));
        assert!(!PianoScaleRoot::C.contains_pitch(64, PianoScale::NaturalMinor));
        assert!(PianoScaleRoot::CSharp.contains_pitch(61, PianoScale::Major));
        assert!(PianoScaleRoot::C.contains_pitch(66, PianoScale::Hirajoshi));
        assert!(!PianoScaleRoot::C.contains_pitch(62, PianoScale::Hirajoshi));
    }

    #[test]
    fn piano_scale_labels_round_trip() {
        for scale in PianoScale::ALL {
            assert_eq!(PianoScale::from_label(scale.label()), Some(scale));
            assert_eq!(scale.intervals().first(), Some(&0));
            assert!(scale.intervals().windows(2).all(|pair| pair[0] < pair[1]));
        }
        assert_eq!(PianoScale::from_label("major"), Some(PianoScale::Major));
        assert_eq!(
            PianoScale::from_label("minor"),
            Some(PianoScale::NaturalMinor)
        );
        assert_eq!(PianoScale::from_label("Ionian"), Some(PianoScale::Major));
        assert_eq!(
            PianoScale::from_label("Aeolian"),
            Some(PianoScale::NaturalMinor)
        );
    }

    #[test]
    fn piano_scale_root_display() {
        assert_eq!(format!("{}", PianoScaleRoot::C), "C");
        assert_eq!(format!("{}", PianoScaleRoot::CSharp), "C#");
        assert_eq!(format!("{}", PianoScaleRoot::FSharp), "F#");
    }

    #[test]
    fn piano_chord_kind_intervals() {
        assert_eq!(PianoChordKind::MajorTriad.intervals(), &[4, 7]);
        assert_eq!(PianoChordKind::MinorTriad.intervals(), &[3, 7]);
        assert_eq!(PianoChordKind::Dominant7.intervals(), &[4, 7, 10]);
        assert_eq!(PianoChordKind::Major7.intervals(), &[4, 7, 11]);
        assert_eq!(PianoChordKind::Minor7.intervals(), &[3, 7, 10]);
    }

    #[test]
    fn piano_chord_kind_display() {
        assert_eq!(format!("{}", PianoChordKind::MajorTriad), "Maj");
        assert_eq!(format!("{}", PianoChordKind::MinorTriad), "Min");
        assert_eq!(format!("{}", PianoChordKind::Dominant7), "7");
    }

    #[test]
    fn piano_scale_chord_selection_contains_all_scales_and_chords() {
        let selections = PianoScaleChordSelection::all();
        assert_eq!(selections.len(), PianoScale::ALL.len() + 5);
        assert!(selections.contains(&PianoScaleChordSelection::Scale(PianoScale::Major)));
        assert!(selections.contains(&PianoScaleChordSelection::Scale(PianoScale::Yo)));
        assert!(selections.contains(&PianoScaleChordSelection::Chord(PianoChordKind::MajorTriad)));
        assert!(selections.contains(&PianoScaleChordSelection::Chord(PianoChordKind::Minor7)));
    }

    #[test]
    fn piano_velocity_kind_display() {
        assert_eq!(
            format!("{}", PianoVelocityKind::NoteVelocity),
            "Note Velocity"
        );
        assert_eq!(
            format!("{}", PianoVelocityKind::ReleaseVelocity),
            "Release Velocity"
        );
    }

    #[test]
    fn generate_audio_model_option_display() {
        assert_eq!(
            format!("{}", GenerateAudioModelOption::HappyNewYear),
            "happy-new-year"
        );
        assert_eq!(format!("{}", GenerateAudioModelOption::Rl), "RL");
    }

    #[test]
    fn curve_editor_draw_line_maps_to_automation_insert_points() {
        let context = ("Track 1".to_string(), TrackAutomationTarget::Volume);
        let points = vec![
            CurveEditorPoint {
                sample: 100,
                value: 0.25,
            },
            CurveEditorPoint {
                sample: 200,
                value: 0.75,
            },
        ];
        let message = Message::draw_line(context, points);
        match message {
            Message::TrackAutomationLaneInsertPoints {
                track_name,
                target,
                points,
            } => {
                assert_eq!(track_name, "Track 1");
                assert_eq!(target, TrackAutomationTarget::Volume);
                assert_eq!(points.len(), 2);
                assert_eq!(points[0].sample, 100);
                assert_eq!(points[0].value, 0.25);
                assert_eq!(points[1].sample, 200);
                assert_eq!(points[1].value, 0.75);
            }
            other => panic!("expected TrackAutomationLaneInsertPoints, got {:?}", other),
        }
    }

    #[test]
    fn curve_editor_delete_point_maps_to_automation_delete_point() {
        let context = ("Track 2".to_string(), TrackAutomationTarget::Balance);
        let message = Message::delete_point(context, 480);
        match message {
            Message::TrackAutomationLaneDeletePoint {
                track_name,
                target,
                sample,
            } => {
                assert_eq!(track_name, "Track 2");
                assert_eq!(target, TrackAutomationTarget::Balance);
                assert_eq!(sample, 480);
            }
            other => panic!("expected TrackAutomationLaneDeletePoint, got {:?}", other),
        }
    }
}
