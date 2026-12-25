use super::*;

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
pub struct ClipVespaSeparationRequest {
    pub track_idx: String,
    pub clip_idx: usize,
    pub clip_name: String,
    pub start: usize,
}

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

pub use maolan_widgets::app::options::MidiEditorViewMode;
