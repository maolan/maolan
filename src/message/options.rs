use super::*;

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
    TrackSettings {
        track_name: String,
        input_latency: String,
        output_latency: String,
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
