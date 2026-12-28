use maolan_editor::app::AudioEditAction;
use maolan_engine::message::DEFAULT_FADE_SAMPLES;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub type PeakPair = [f32; 2];
pub type ClipPeaksData = Vec<Vec<PeakPair>>;
pub type ClipPeaks = Arc<ClipPeaksData>;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AudioClipLayer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub color: Option<u32>,
    #[serde(default)]
    pub kind: maolan_engine::message::AudioClipLayerKind,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub solo: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub donor_point_indices: Vec<usize>,
    pub clip: AudioClip,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct AudioClip {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub start: usize,
    pub length: usize,
    pub offset: usize,
    #[serde(default)]
    pub input_channel: usize,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub reversed: bool,
    #[serde(default)]
    pub groove: Option<maolan_engine::groove::GrooveSettings>,
    #[serde(default)]
    pub gain_db: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edit_actions: Vec<AudioEditAction>,
    #[serde(skip)]
    pub max_length_samples: usize,
    #[serde(default)]
    pub source_length_samples: usize,
    pub peaks_file: Option<String>,
    #[serde(skip, default)]
    pub peaks: ClipPeaks,
    #[serde(default = "default_fade_enabled")]
    pub fade_enabled: bool,
    #[serde(default = "default_fade_samples")]
    pub fade_in_samples: usize,
    #[serde(default = "default_fade_samples")]
    pub fade_out_samples: usize,
    #[serde(default)]
    pub pitch_correction_preview_name: Option<String>,
    #[serde(default)]
    pub pitch_correction_source_name: Option<String>,
    #[serde(default)]
    pub pitch_correction_source_offset: Option<usize>,
    #[serde(default)]
    pub pitch_correction_source_length: Option<usize>,
    #[serde(default)]
    pub pitch_correction_points: Vec<crate::state::PitchCorrectionPoint>,
    #[serde(default)]
    pub pitch_correction_frame_likeness: Option<f32>,
    #[serde(default)]
    pub pitch_correction_inertia_ms: Option<u16>,
    #[serde(default)]
    pub pitch_correction_formant_compensation: Option<bool>,
    #[serde(default)]
    pub pitch_correction_detector: maolan_engine::message::PitchCorrectionDetector,
    #[serde(default)]
    pub pitch_correction_mode: maolan_engine::message::PitchCorrectionMode,
    #[serde(default)]
    pub take_lane_override: Option<usize>,
    #[serde(default = "default_take_lane_flag")]
    pub take_lane_pinned: bool,
    #[serde(default = "default_take_lane_flag")]
    pub take_lane_locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_graph_json: Option<Value>,
    #[serde(default)]
    pub grouped_clips: Vec<AudioClip>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<AudioClipLayer>,
    #[serde(default)]
    pub content_kind: maolan_engine::message::PitchContentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_manifest: Option<maolan_engine::message::LayeredClipManifest>,
}

fn default_fade_enabled() -> bool {
    true
}

fn default_fade_samples() -> usize {
    DEFAULT_FADE_SAMPLES
}

fn default_take_lane_flag() -> bool {
    false
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct MIDIClip {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub start: usize,
    pub length: usize,
    pub offset: usize,
    #[serde(default)]
    pub input_channel: usize,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub reversed: bool,
    #[serde(default)]
    pub groove: Option<maolan_engine::groove::GrooveSettings>,
    #[serde(skip)]
    pub max_length_samples: usize,
    #[serde(default)]
    pub take_lane_override: Option<usize>,
    #[serde(default = "default_take_lane_flag")]
    pub take_lane_pinned: bool,
    #[serde(default = "default_take_lane_flag")]
    pub take_lane_locked: bool,
    #[serde(default)]
    pub grouped_clips: Vec<MIDIClip>,
}

pub fn generate_clip_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl AudioClip {
    pub fn is_group(&self) -> bool {
        !self.grouped_clips.is_empty()
    }

    pub fn normalize_group_children(&mut self) {
        for child in &mut self.grouped_clips {
            child.fade_enabled = false;
            child.fade_in_samples = 0;
            child.fade_out_samples = 0;
            child.normalize_group_children();
        }
    }

    pub fn ensure_id(&mut self) {
        if self.id.is_empty() {
            self.id = generate_clip_id();
        }
        for child in &mut self.grouped_clips {
            child.ensure_id();
        }
        for layer in &mut self.layers {
            layer.clip.ensure_id();
        }
    }

    pub fn from_vespa_manifest(
        manifest: &maolan_vespa::SeparationManifest,
        output_directory: &Path,
        name: String,
        start: usize,
    ) -> Self {
        const COLORS: [u32; 5] = [0x7aa2f7, 0xbb9af7, 0x7dcfff, 0x9ece6a, 0xe0af68];
        let frames = manifest.frames as usize;
        let mut clip = AudioClip {
            id: generate_clip_id(),
            name,
            start,
            length: frames,
            max_length_samples: frames,
            source_length_samples: frames,
            pitch_correction_source_offset: Some(manifest.source_offset as usize),
            pitch_correction_detector: maolan_engine::message::PitchCorrectionDetector::Vespa,
            content_kind: maolan_engine::message::PitchContentKind::Vocal,
            layer_manifest: Some(maolan_engine::message::LayeredClipManifest {
                models: vec![
                    maolan_engine::message::LayeredModelVersion {
                        name: "vespa".to_string(),
                        version: manifest.models.vespa.clone(),
                    },
                    maolan_engine::message::LayeredModelVersion {
                        name: "m0tet".to_string(),
                        version: manifest.models.m0tet.clone(),
                    },
                ],
                weight_license: manifest.weight_license.clone(),
                source_offset: manifest.source_offset as usize,
            }),
            ..AudioClip::default()
        };
        clip.layers = manifest
            .voices
            .iter()
            .map(|voice| {
                let layer_clip = AudioClip {
                    pitch_correction_points: vespa_pitch_points(manifest, voice),
                    pitch_correction_detector:
                        maolan_engine::message::PitchCorrectionDetector::Vespa,
                    ..vespa_layer_clip(output_directory.join(&voice.audio_file), start, frames)
                };
                AudioClipLayer {
                    id: format!("voice-{}", voice.slot),
                    name: format!("Voice {}", voice.slot + 1),
                    role: None,
                    color: Some(COLORS[voice.slot as usize % COLORS.len()]),
                    kind: maolan_engine::message::AudioClipLayerKind::Separated,
                    muted: false,
                    solo: false,
                    donor_point_indices: Vec::new(),
                    clip: layer_clip,
                }
            })
            .collect();
        clip.layers.push(AudioClipLayer {
            id: "residual".to_string(),
            name: "Residual".to_string(),
            role: None,
            color: Some(0x56_57_5f),
            kind: maolan_engine::message::AudioClipLayerKind::Residual,
            muted: false,
            solo: false,
            donor_point_indices: Vec::new(),
            clip: vespa_layer_clip(
                output_directory.join(&manifest.residual_file),
                start,
                frames,
            ),
        });
        clip
    }
}

fn vespa_layer_clip(path: PathBuf, start: usize, frames: usize) -> AudioClip {
    AudioClip {
        id: generate_clip_id(),
        name: path.display().to_string(),
        start,
        length: frames,
        max_length_samples: frames,
        source_length_samples: frames,
        fade_enabled: false,
        fade_in_samples: 0,
        fade_out_samples: 0,
        ..AudioClip::default()
    }
}

fn vespa_pitch_points(
    manifest: &maolan_vespa::SeparationManifest,
    voice: &maolan_vespa::SeparatedVoice,
) -> Vec<crate::state::PitchCorrectionPoint> {
    voice
        .f0_hz
        .iter()
        .zip(&manifest.frame_times_seconds)
        .enumerate()
        .filter_map(|(index, (&frequency, &time))| {
            if frequency <= 0.0 {
                return None;
            }
            let start_sample = (time * f64::from(manifest.source_sample_rate)).round() as usize;
            let end_sample = manifest
                .frame_times_seconds
                .get(index + 1)
                .map(|next| (*next * f64::from(manifest.source_sample_rate)).round() as usize)
                .unwrap_or(manifest.frames as usize);
            let midi_pitch = 69.0 + 12.0 * (frequency / 440.0).log2();
            Some(crate::state::PitchCorrectionPoint {
                layer_id: Some(format!("voice-{}", voice.slot)),
                note_id: None,
                start_sample,
                length_samples: end_sample.saturating_sub(start_sample).max(1),
                detected_midi_pitch: midi_pitch,
                target_midi_pitch: midi_pitch,
                clarity: 1.0,
            })
        })
        .collect()
}

impl MIDIClip {
    pub fn is_group(&self) -> bool {
        !self.grouped_clips.is_empty()
    }

    pub fn normalize_group_children(&mut self) {
        for child in &mut self.grouped_clips {
            child.normalize_group_children();
        }
    }

    pub fn ensure_id(&mut self) {
        if self.id.is_empty() {
            self.id = generate_clip_id();
        }
        for child in &mut self.grouped_clips {
            child.ensure_id();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AudioClip, MIDIClip, PeakPair};
    use serde_json::json;

    #[test]
    fn audio_clip_plugin_graph_json_round_trips() {
        let clip = AudioClip {
            name: "clip.wav".to_string(),
            plugin_graph_json: Some(json!({
                "plugins": [{"format": "CLAP", "uri": "clipfx.clap"}],
                "connections": []
            })),
            ..AudioClip::default()
        };

        let value = serde_json::to_value(&clip).expect("serialize");
        let restored: AudioClip = serde_json::from_value(value).expect("deserialize");

        assert_eq!(restored.plugin_graph_json, clip.plugin_graph_json);
    }

    #[test]
    fn clip_grooves_serde_round_trip() {
        let audio = AudioClip {
            groove: Some(maolan_engine::groove::GrooveSettings::default()),
            ..AudioClip::default()
        };
        let midi = MIDIClip {
            groove: Some(maolan_engine::groove::GrooveSettings::default()),
            ..MIDIClip::default()
        };

        let restored_audio: AudioClip =
            serde_json::from_value(serde_json::to_value(&audio).expect("serialize audio"))
                .expect("deserialize audio");
        let restored_midi: MIDIClip =
            serde_json::from_value(serde_json::to_value(&midi).expect("serialize midi"))
                .expect("deserialize midi");

        assert_eq!(restored_audio.groove, audio.groove);
        assert_eq!(restored_midi.groove, midi.groove);
    }

    #[test]
    fn normalize_group_children_clears_audio_child_fades_recursively() {
        let mut clip = AudioClip {
            grouped_clips: vec![AudioClip {
                fade_enabled: true,
                fade_in_samples: 32,
                fade_out_samples: 48,
                grouped_clips: vec![AudioClip {
                    fade_enabled: true,
                    fade_in_samples: 12,
                    fade_out_samples: 18,
                    ..AudioClip::default()
                }],
                ..AudioClip::default()
            }],
            ..AudioClip::default()
        };

        clip.normalize_group_children();

        assert!(!clip.grouped_clips[0].fade_enabled);
        assert_eq!(clip.grouped_clips[0].fade_in_samples, 0);
        assert_eq!(clip.grouped_clips[0].fade_out_samples, 0);
        assert!(!clip.grouped_clips[0].grouped_clips[0].fade_enabled);
        assert_eq!(clip.grouped_clips[0].grouped_clips[0].fade_in_samples, 0);
        assert_eq!(clip.grouped_clips[0].grouped_clips[0].fade_out_samples, 0);
    }

    #[test]
    fn normalize_group_children_clears_midi_child_fades_recursively() {
        let mut clip = MIDIClip {
            grouped_clips: vec![MIDIClip {
                grouped_clips: vec![MIDIClip {
                    ..MIDIClip::default()
                }],
                ..MIDIClip::default()
            }],
            ..MIDIClip::default()
        };

        clip.normalize_group_children();

        assert_eq!(clip.grouped_clips.len(), 1);
        assert_eq!(clip.grouped_clips[0].grouped_clips.len(), 1);
    }

    #[test]
    fn vespa_manifest_becomes_vocal_layers() {
        let manifest = maolan_vespa::SeparationManifest {
            source_sample_rate: 48_000,
            source_offset: 0,
            frames: 48_000,
            frame_times_seconds: vec![0.0, 0.005],
            voices: vec![maolan_vespa::SeparatedVoice {
                slot: 0,
                audio_file: std::path::PathBuf::from("voice_0.wav"),
                f0_hz: vec![440.0, 442.0],
                timbre_embeddings: Vec::new(),
            }],
            residual_file: std::path::PathBuf::from("residual.wav"),
            models: maolan_vespa::ModelVersions {
                vespa: "0.1".to_string(),
                m0tet: "0.2".to_string(),
            },
            weight_license: "CC BY-NC 4.0".to_string(),
        };
        let clip = AudioClip::from_vespa_manifest(
            &manifest,
            std::path::Path::new("/tmp/choir"),
            "choir.wav".to_string(),
            128,
        );
        assert_eq!(
            clip.content_kind,
            maolan_engine::message::PitchContentKind::Vocal
        );
        assert_eq!(clip.layers.len(), 2);
        assert_eq!(clip.layers[0].name, "Voice 1");
        assert_eq!(clip.layers[0].clip.start, 128);
        assert_eq!(clip.layers[0].clip.pitch_correction_points.len(), 2);
        assert!(
            (clip.layers[0].clip.pitch_correction_points[0].detected_midi_pitch - 69.0).abs()
                < 0.001
        );
        assert_eq!(
            clip.layers[0].clip.pitch_correction_points[1].target_midi_pitch,
            clip.layers[0].clip.pitch_correction_points[1].detected_midi_pitch
        );
        assert_eq!(
            clip.layers[1].kind,
            maolan_engine::message::AudioClipLayerKind::Residual
        );
        assert_eq!(clip.layer_manifest.unwrap().models.len(), 2);
    }

    #[test]
    fn audio_clip_default_creation() {
        let clip = AudioClip::default();
        assert_eq!(clip.name, "");
        assert_eq!(clip.start, 0);
        assert_eq!(clip.length, 0);
    }

    #[test]
    fn midi_clip_default_values() {
        let clip = MIDIClip::default();
        assert_eq!(clip.start, 0);
        assert_eq!(clip.length, 0);
        assert_eq!(clip.offset, 0);
    }

    #[test]
    fn peak_pair_creation() {
        let pair: PeakPair = [0.5, -0.3];
        assert!((pair[0] - 0.5).abs() < f32::EPSILON);
        assert!((pair[1] - (-0.3)).abs() < f32::EPSILON);
    }

    #[test]
    fn audio_clip_creation() {
        let clip = AudioClip {
            name: "test.wav".to_string(),
            start: 100,
            length: 500,
            offset: 50,
            ..AudioClip::default()
        };
        assert_eq!(clip.name, "test.wav");
        assert_eq!(clip.start, 100);
        assert_eq!(clip.length, 500);
        assert_eq!(clip.offset, 50);
    }

    #[test]
    fn midi_clip_creation() {
        let clip = MIDIClip {
            name: "test.mid".to_string(),
            start: 200,
            length: 1000,
            offset: 100,
            ..MIDIClip::default()
        };
        assert_eq!(clip.name, "test.mid");
        assert_eq!(clip.start, 200);
        assert_eq!(clip.length, 1000);
    }
}
