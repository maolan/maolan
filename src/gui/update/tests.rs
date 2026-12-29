use super::Maolan;
use crate::message::PianoScale;
use crate::state::{AudioClip, PitchCorrectionData, PitchCorrectionPoint, Track};
use maolan_engine::kind::Kind;
use maolan_engine::message::Action;

fn sample_vespa_manifest() -> maolan_vespa::SeparationManifest {
    maolan_vespa::SeparationManifest {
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
    }
}

fn app_with_layered_clip() -> Maolan {
    let app = Maolan::default();
    let manifest = sample_vespa_manifest();
    let clip = AudioClip::from_vespa_manifest(
        &manifest,
        std::path::Path::new("/tmp/choir"),
        "choir.wav".to_string(),
        0,
    );
    let mut state = app.state.write().expect("state lock poisoned");
    let mut track = Track::new("track".to_string(), 1.0, 1, 1, 0, 0);
    let mut clip = clip;
    clip.pitch_correction_frame_likeness = Some(1.0);
    track.audio.clips.push(clip.clone());
    state.tracks.push(track);
    state.pitch_correction = Some(Maolan::layered_pitch_correction_data(
        &clip,
        "track".to_string(),
        0,
    ));
    state.pitch_correction_active_layers =
        Some(clip.layers.iter().map(|layer| layer.id.clone()).collect());
    drop(state);
    app
}

#[test]
fn vespa_messages_reach_clip_handler() {
    let mut app = Maolan {
        session_dir: Some(std::path::PathBuf::new()),
        ..Maolan::default()
    };
    app.state
        .write()
        .expect("state lock poisoned")
        .clip_context_menu = Some(crate::state::ClipContextMenuState {
        clip: crate::state::ClipId {
            track_idx: "missing".to_string(),
            clip_idx: 0,
            kind: Kind::Audio,
        },
        anchor: Default::default(),
    });

    let _ = app.update(crate::message::Message::ClipOpenPitchCorrection {
        track_idx: "missing".to_string(),
        clip_idx: 0,
    });
    let state = app.state.read().expect("state lock poisoned");
    assert!(state.clip_context_menu.is_none());
    assert_eq!(state.message, "Audio clip not found");
    drop(state);

    let _ = app.update(crate::message::Message::ClipVespaSeparationFinished {
        request: crate::message::ClipVespaSeparationRequest {
            track_idx: "missing".to_string(),
            clip_idx: 0,
            clip_name: "missing.wav".to_string(),
            start: 0,
        },
        result: Err("unused".to_string()),
    });
    assert_eq!(
        app.state.read().expect("state lock poisoned").message,
        "Vocal separation finished, but the original clip no longer exists"
    );
}

#[test]
fn vespa_separation_preserves_original_peaks() {
    let manifest = sample_vespa_manifest();
    let mut app = Maolan::default();
    let peaks: crate::state::ClipPeaks = std::sync::Arc::new(vec![vec![[-0.75, 0.75]]]);
    let mut track = Track::new("track".to_string(), 1.0, 1, 1, 0, 0);
    track.audio.clips.push(AudioClip {
        id: "source-id".to_string(),
        name: "audio/source.wav".to_string(),
        start: 128,
        length: 48_000,
        peaks_file: Some("peaks/source.json".to_string()),
        peaks: peaks.clone(),
        ..AudioClip::default()
    });
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);

    let _ = app.finish_vespa_separation(
        crate::message::ClipVespaSeparationRequest {
            track_idx: "track".to_string(),
            clip_idx: 0,
            clip_name: "audio/source.wav".to_string(),
            start: 128,
        },
        Ok((manifest.clone(), std::path::PathBuf::from("/tmp/choir"))),
    );

    let key = Maolan::audio_clip_key("track", "audio/source.wav", 128, 48_000, 0);
    assert_eq!(
        app.pending.pending_precomputed_peaks.get(&key),
        Some(&peaks)
    );

    let mut layered = AudioClip::from_vespa_manifest(
        &manifest,
        std::path::Path::new("/tmp/choir"),
        "audio/source.wav".to_string(),
        128,
    );
    layered.peaks_file = Some("peaks/source.json".to_string());
    let _ = app.update(crate::message::Message::Response(Ok(
        Action::AddGroupedClip {
            track_name: "track".to_string(),
            kind: Kind::Audio,
            audio_clip: Some(Box::new(Maolan::audio_clip_to_data(&layered))),
            midi_clip: None,
        },
    )));

    let state = app.state.read().expect("state lock poisoned");
    let clip = state.tracks[0].audio.clips.last().expect("layered clip");
    assert_eq!(clip.peaks, peaks);
    assert_eq!(clip.peaks_file.as_deref(), Some("peaks/source.json"));
}

#[test]
fn clip_plugin_graph_json_or_default_uses_track_io_counts() {
    let graph = Maolan::clip_plugin_graph_json_or_default(None, 1, 1);
    let connections = graph["connections"].as_array().expect("connections array");

    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0]["from_node"], serde_json::json!("TrackInput"));
    assert_eq!(connections[0]["to_node"], serde_json::json!("TrackOutput"));
    assert_eq!(connections[0]["from_port"].as_u64(), Some(0));
    assert_eq!(connections[0]["to_port"].as_u64(), Some(0));
}

#[test]
fn confirmed_clip_length_change_forks_copied_clip_identity_after_live_resize() {
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut track = Track::new("Synth".to_string(), 1.0, 2, 2, 0, 0);
        track.audio.clips.push(AudioClip {
            id: "shared-id".to_string(),
            name: "audio/Synth.wav".to_string(),
            start: 0,
            length: 465_454,
            ..AudioClip::default()
        });
        track.audio.clips.push(AudioClip {
            id: "shared-id".to_string(),
            name: "audio/Synth.wav".to_string(),
            start: 465_454,
            length: 930_909,
            ..AudioClip::default()
        });
        state.tracks.push(track);
    }

    let action = app.action_with_confirmed_clip_length_change(Action::SetClipBounds {
        track_name: "Synth".to_string(),
        clip_index: 0,
        kind: Kind::Audio,
        start: 0,
        length: 465_454,
        offset: 0,
    });

    let Action::ApplyGroupedActions(actions) = action else {
        panic!("length-changing copied clip should fork identity before bounds update");
    };
    assert_eq!(actions.len(), 2);
    match &actions[0] {
        Action::SetClipIdentity {
            track_name,
            clip_index,
            kind,
            new_id,
            new_name,
        } => {
            assert_eq!(track_name, "Synth");
            assert_eq!(*clip_index, 0);
            assert_eq!(*kind, Kind::Audio);
            assert_ne!(new_id, "shared-id");
            assert_eq!(new_name, "audio/Synth_1.wav");
        }
        other => panic!("expected SetClipIdentity, got {other:?}"),
    }
    assert!(matches!(actions[1], Action::SetClipBounds { .. }));
}

#[test]
fn current_pitch_correction_action_uses_editor_state_immediately() {
    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut track = Track::new("track".to_string(), 1.0, 1, 1, 0, 0);
        track.audio.clips.push(AudioClip {
            name: "audio/clip.wav".to_string(),
            start: 12,
            length: 4800,
            offset: 24,
            pitch_correction_source_name: Some("audio/source.wav".to_string()),
            pitch_correction_source_offset: Some(48),
            pitch_correction_source_length: Some(4096),
            pitch_correction_preview_name: Some("audio/preview.wav".to_string()),
            ..AudioClip::default()
        });
        state.tracks.push(track);
        state.pitch_correction = Some(PitchCorrectionData {
            track_idx: "track".to_string(),
            clip_index: 0,
            clip_name: "audio/clip.wav".to_string(),
            clip_length_samples: 4800,
            frame_likeness: 0.75,
            raw_points: vec![],
            points: vec![PitchCorrectionPoint {
                layer_id: None,
                note_id: None,
                start_sample: 64,
                length_samples: 128,
                detected_midi_pitch: 60.25,
                target_midi_pitch: 61.5,
                clarity: 0.9,
            }],
        });
        state.pitch_correction_inertia_ms = 333;
        state.pitch_correction_formant_compensation = false;
    }

    let action = app
        .current_pitch_correction_action()
        .expect("pitch correction action");

    match action {
        Action::SetClipPitchCorrection {
            layer_id: None,
            track_name,
            clip_index,
            preview_name,
            source_name,
            source_offset,
            source_length,
            pitch_correction_points,
            pitch_correction_frame_likeness,
            pitch_correction_inertia_ms,
            pitch_correction_formant_compensation,
        } => {
            assert_eq!(track_name, "track");
            assert_eq!(clip_index, 0);
            assert_eq!(preview_name.as_deref(), Some("audio/preview.wav"));
            assert_eq!(source_name.as_deref(), Some("audio/source.wav"));
            assert_eq!(source_offset, Some(48));
            assert_eq!(source_length, Some(4096));
            assert_eq!(pitch_correction_points.len(), 1);
            assert_eq!(pitch_correction_points[0].target_midi_pitch, 61.5);
            assert_eq!(pitch_correction_frame_likeness, Some(0.75));
            assert_eq!(pitch_correction_inertia_ms, Some(333));
            assert_eq!(pitch_correction_formant_compensation, Some(false));
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn current_pitch_correction_action_updates_each_layer_independently() {
    let app = app_with_layered_clip();
    app.state
        .write()
        .expect("state lock poisoned")
        .pitch_correction_vibrato_depth = 0.5;
    let (base_detected, base_target, raw_detected) = {
        let state = app.state.read().expect("state lock poisoned");
        let pitch = state.pitch_correction.as_ref().unwrap();
        (
            pitch.points[0].detected_midi_pitch,
            pitch.points[0].target_midi_pitch,
            pitch.raw_points[1].detected_midi_pitch,
        )
    };
    let action = app
        .current_pitch_correction_action()
        .expect("layered pitch correction action");
    let Action::ApplyGroupedActions(actions) = action else {
        panic!("expected grouped layer actions");
    };
    assert_eq!(actions.len(), 2);
    match &actions[0] {
        Action::SetClipPitchCorrection {
            layer_id,
            source_name,
            pitch_correction_points,
            ..
        } => {
            assert_eq!(layer_id.as_deref(), Some("voice-0"));
            assert_eq!(source_name.as_deref(), Some("/tmp/choir/voice_0.wav"));
            assert_eq!(pitch_correction_points.len(), 2);
            let expected = base_target + (raw_detected - base_detected) * 0.5;
            assert!(
                (pitch_correction_points[1].target_midi_pitch - expected).abs() < 0.001,
                "{pitch_correction_points:?}"
            );
        }
        other => panic!("unexpected layer action: {other:?}"),
    }
    match &actions[1] {
        Action::SetClipPitchCorrection {
            layer_id,
            pitch_correction_points,
            ..
        } => {
            assert_eq!(layer_id.as_deref(), Some("residual"));
            assert!(pitch_correction_points.is_empty());
        }
        other => panic!("unexpected residual action: {other:?}"),
    }
}

#[test]
fn selecting_a_singer_updates_active_and_primary_layers() {
    let mut app = app_with_layered_clip();
    let _ = app.update(crate::message::Message::PitchCorrectionLayerSelected(
        "voice-0".to_string(),
    ));
    let state = app.state.read().expect("state lock poisoned");
    assert!(
        !state
            .pitch_correction_active_layers
            .as_ref()
            .unwrap()
            .contains("voice-0")
    );
    assert_eq!(
        state.pitch_correction_primary_layer.as_deref(),
        Some("voice-0")
    );
}

#[test]
fn copy_harmony_creates_generated_layer_from_selected_singer() {
    let mut app = app_with_layered_clip();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.pitch_correction_selected_points.insert(0);
        state.pitch_correction_primary_layer = Some("voice-0".to_string());
    }
    let _ = app.update(crate::message::Message::PitchCorrectionCopyHarmony);
    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert_eq!(clip.layers.len(), 3);
    let harmony = &clip.layers[2];
    assert_eq!(harmony.name, "Voice 1 Harmony 1");
    assert_eq!(harmony.donor_point_indices, vec![0]);
    assert_eq!(harmony.clip.pitch_correction_points.len(), 1);
    assert_eq!(
        harmony.clip.pitch_correction_points[0].layer_id.as_deref(),
        Some("voice-0-harmony-1")
    );
    assert_eq!(
        harmony.kind,
        maolan_engine::message::AudioClipLayerKind::Harmony {
            source_layer_id: "voice-0".to_string(),
        }
    );
}

#[test]
fn instrument_notes_can_be_drawn_but_vocal_notes_require_a_donor() {
    let mut app = app_with_layered_clip();
    let position = maolan_widgets::iced::Point::new(480.0, 100.0);
    let _ = app.update(crate::message::Message::PitchCorrectionDrawNote { position });
    assert_eq!(
        app.state.read().expect("state lock poisoned").tracks[0]
            .audio
            .clips[0]
            .layers
            .len(),
        2
    );

    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .content_kind = maolan_engine::message::PitchContentKind::Instrument;
    let _ = app.update(crate::message::Message::PitchCorrectionDrawNote { position });
    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert_eq!(clip.layers.len(), 3);
    assert_eq!(clip.layers[2].donor_point_indices, vec![0]);
    assert_eq!(clip.layers[2].clip.pitch_correction_points.len(), 1);
    assert!(
        clip.layers[2].clip.pitch_correction_points[0]
            .target_midi_pitch
            .is_finite()
    );
}

#[test]
fn layer_mute_and_solo_update_clip_state() {
    let mut app = app_with_layered_clip();
    let _ = app.update(crate::message::Message::PitchCorrectionLayerMuteChanged {
        layer_id: "voice-0".to_string(),
        muted: true,
    });
    let _ = app.update(crate::message::Message::PitchCorrectionLayerSoloChanged {
        layer_id: "residual".to_string(),
        solo: true,
    });
    let state = app.state.read().expect("state lock poisoned");
    assert!(state.tracks[0].audio.clips[0].layers[0].muted);
    assert!(state.tracks[0].audio.clips[0].layers[1].solo);
}

#[test]
fn layered_clip_bounds_stay_aligned_when_trimmed() {
    let app = app_with_layered_clip();
    let mut clip = app.state.read().expect("state lock poisoned").tracks[0]
        .audio
        .clips[0]
        .clone();
    clip.start = 200;
    clip.length = 1_000;
    let data = Maolan::audio_clip_to_data(&clip);
    assert_eq!(data.layers.len(), 2);
    for layer in data.layers {
        assert_eq!(layer.clip.start, 200);
        assert_eq!(layer.clip.length, 1_000);
        assert_eq!(layer.clip.offset, 200);
    }
}

#[test]
fn audio_clip_add_action_inherits_track_content_kind() {
    let app = app_with_layered_clip();
    app.state.write().expect("state lock poisoned").tracks[0].pitch_content_kind =
        maolan_engine::message::PitchContentKind::Vocal;
    let action = app.audio_clip_add_action("new-clip", "track", &AudioClip::default(), 0, 4800);
    let Action::ApplyGroupedActions(actions) = action else {
        panic!("expected grouped content-kind and add-clip actions");
    };
    assert!(matches!(
        actions.first(),
        Some(Action::TrackSetContentKind {
            content_kind: maolan_engine::message::PitchContentKind::Vocal,
            ..
        })
    ));
    assert!(matches!(actions.get(1), Some(Action::AddClip { .. })));
}

#[test]
fn normalize_period_frames_power_of_two() {
    assert_eq!(Maolan::normalize_period_frames(64), 64);
    assert_eq!(Maolan::normalize_period_frames(512), 512);
    assert_eq!(Maolan::normalize_period_frames(4096), 4096);
}

#[test]
fn normalize_period_frames_non_power_of_two() {
    assert_eq!(Maolan::normalize_period_frames(100), 128);
    assert_eq!(Maolan::normalize_period_frames(500), 512);
    assert_eq!(Maolan::normalize_period_frames(3000), 4096);
}

#[test]
fn normalize_period_frames_clamps_to_bounds() {
    assert_eq!(Maolan::normalize_period_frames(0), 1);
    assert_eq!(Maolan::normalize_period_frames(5), 8);
    assert_eq!(Maolan::normalize_period_frames(100000), 65536);
}

#[test]
fn quantize_meter_db_clamps_and_steps() {
    assert_eq!(Maolan::quantize_meter_db(-100.0), -90.0);
    assert_eq!(Maolan::quantize_meter_db(25.0), 20.0);

    assert_eq!(Maolan::quantize_meter_db(5.3), 5.0);
    assert_eq!(Maolan::quantize_meter_db(5.7), 6.0);
}

#[test]
fn deterministic_note_jitter_is_deterministic() {
    let j1 = Maolan::deterministic_note_jitter(100, 200, 10);
    let j2 = Maolan::deterministic_note_jitter(100, 200, 10);
    assert_eq!(j1, j2);
}

#[test]
fn deterministic_note_jitter_respects_amplitude() {
    let j1 = Maolan::deterministic_note_jitter(100, 200, 10);
    assert!((-10..=10).contains(&j1));
}

#[test]
fn nearest_scale_pitch_major() {
    assert_eq!(Maolan::nearest_scale_pitch(0, 0, PianoScale::Major), 0);
    assert_eq!(Maolan::nearest_scale_pitch(1, 0, PianoScale::Major), 0);
    assert_eq!(Maolan::nearest_scale_pitch(6, 0, PianoScale::Major), 5);
}

#[test]
fn nearest_scale_pitch_minor() {
    assert_eq!(
        Maolan::nearest_scale_pitch(0, 0, PianoScale::NaturalMinor),
        0
    );
    assert_eq!(
        Maolan::nearest_scale_pitch(1, 0, PianoScale::NaturalMinor),
        0
    );
    assert_eq!(
        Maolan::nearest_scale_pitch(4, 0, PianoScale::NaturalMinor),
        3
    );
}

#[test]
fn nearest_scale_pitch_uses_selected_scale() {
    assert_eq!(Maolan::nearest_scale_pitch(5, 0, PianoScale::Hirajoshi), 4);
    assert_eq!(
        Maolan::nearest_scale_pitch(5, 0, PianoScale::MinorPentatonic),
        5
    );
    assert_eq!(Maolan::nearest_scale_pitch(6, 0, PianoScale::WholeTone), 6);
}

#[test]
fn format_sysex_hex_formats_bytes() {
    assert_eq!(Maolan::format_sysex_hex(&[0xF0, 0x01, 0x02]), "F0 01 02");
    assert_eq!(Maolan::format_sysex_hex(&[]), "");
}

#[test]
fn parse_sysex_hex_parses_valid_hex() {
    assert_eq!(
        Maolan::parse_sysex_hex("01 02").unwrap(),
        vec![0xF0, 0x01, 0x02, 0xF7]
    );
    assert_eq!(
        Maolan::parse_sysex_hex("f0,01,02").unwrap(),
        vec![0xF0, 0x01, 0x02, 0xF7]
    );
}

#[test]
fn parse_sysex_hex_rejects_invalid() {
    assert!(Maolan::parse_sysex_hex("GG HH").is_err());
    assert!(Maolan::parse_sysex_hex("").is_err());
}

#[test]
fn timing_at_sample_basic() {
    let state = crate::state::StateData {
        tempo: 120.0,
        time_signature_num: 4,
        time_signature_denom: 4,
        hw_sample_rate_hz: 48000,
        ..Default::default()
    };

    let (bpm, num, denom) = Maolan::timing_at_sample(&state, 0);
    assert_eq!(bpm, 120.0);
    assert_eq!(num, 4);
    assert_eq!(denom, 4);
}

#[test]
fn automation_key_equality() {
    use crate::message::TrackAutomationTarget;

    let key1 = Maolan::automation_key(&TrackAutomationTarget::Volume);
    let key2 = Maolan::automation_key(&TrackAutomationTarget::Volume);
    let key3 = Maolan::automation_key(&TrackAutomationTarget::Balance);
    let key4 = Maolan::automation_key(&TrackAutomationTarget::MidiCc { channel: 0, cc: 7 });

    assert_eq!(key1, key2);
    assert_ne!(key1, key3);
    assert_ne!(key1, key4);
}

#[test]
fn key_has_explicit_gesture_lifecycle() {
    use super::AutomationWriteKey;

    assert!(!Maolan::key_has_explicit_gesture_lifecycle(
        AutomationWriteKey::Volume
    ));
    assert!(Maolan::key_has_explicit_gesture_lifecycle(
        AutomationWriteKey::Clap {
            instance_id: 0,
            param_id: 0
        }
    ));
}

#[test]
fn complete_pending_save_writes_track_template() {
    use std::{
        fs,
        sync::LazyLock,
        sync::Mutex,
        time::{SystemTime, UNIX_EPOCH},
    };

    static GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
    let _guard = GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_complete_pending_save_{unique}"));
    let template_path = temp_home.join(".config/maolan/daw/track_templates/Drums");

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let mut app = Maolan::default();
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
        state
            .plugin_graphs_by_track
            .insert("Drums".to_string(), (vec![], vec![]));
    }

    // Simulate the last pending snapshot having already been removed.
    app.pending.pending_save_path = Some(template_path.to_string_lossy().to_string());
    app.pending.pending_save_tracks.clear();
    app.pending.pending_save_clap_tracks.clear();
    app.pending.pending_save_clap_clips.clear();
    app.pending.pending_save_is_template = false;

    let _task = app.complete_pending_save("Drums");

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    assert!(
        template_path.join("track.json").exists(),
        "track template save should write track.json"
    );
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn save_folder_track_template_writes_children() {
    use std::{
        fs,
        sync::LazyLock,
        sync::Mutex,
        time::{SystemTime, UNIX_EPOCH},
    };

    static GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
    let _guard = GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home = std::env::temp_dir().join(format!("maolan_save_folder_template_{unique}"));
    let template_path = temp_home.join(".config/maolan/daw/track_templates/Drums");

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut folder = crate::state::Track::new("Drums".to_string(), 0.0, 2, 2, 0, 0);
        folder.is_folder = true;
        state.tracks.push(folder);
        let mut kick = crate::state::Track::new("Kick".to_string(), 0.0, 1, 1, 0, 0);
        kick.parent_track = Some("Drums".to_string());
        state.tracks.push(kick);
        let mut snare = crate::state::Track::new("Snare".to_string(), 0.0, 1, 1, 0, 0);
        snare.parent_track = Some("Drums".to_string());
        state.tracks.push(snare);
        state
            .plugin_graphs_by_track
            .insert("Drums".to_string(), (vec![], vec![]));
        state
            .plugin_graphs_by_track
            .insert("Kick".to_string(), (vec![], vec![]));
        state
            .plugin_graphs_by_track
            .insert("Snare".to_string(), (vec![], vec![]));
    }

    let _task = app.save_track_as_template("Drums", template_path.to_string_lossy().to_string());

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    let track_json_path = template_path.join("track.json");
    assert!(
        track_json_path.exists(),
        "folder template save should write track.json"
    );
    let saved: serde_json::Value = serde_json::from_reader(std::io::BufReader::new(
        fs::File::open(&track_json_path).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        saved["track"]["is_folder"].as_bool(),
        Some(true),
        "root track should be marked as folder"
    );
    let children = saved["children"]
        .as_array()
        .expect("children array expected");
    assert_eq!(children.len(), 2);
    let child_names: std::collections::HashSet<String> = children
        .iter()
        .filter_map(|c| c["track"]["name"].as_str().map(String::from))
        .collect();
    assert!(child_names.contains("Kick"));
    assert!(child_names.contains("Snare"));
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn save_nested_folder_track_template_writes_children_recursively() {
    use std::{
        fs,
        sync::LazyLock,
        sync::Mutex,
        time::{SystemTime, UNIX_EPOCH},
    };

    static GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
    let _guard = GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home =
        std::env::temp_dir().join(format!("maolan_save_nested_folder_template_{unique}"));
    let template_path = temp_home.join(".config/maolan/daw/track_templates/Drums");

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut drums = crate::state::Track::new("Drums".to_string(), 0.0, 2, 2, 0, 0);
        drums.is_folder = true;
        state.tracks.push(drums);
        let mut perc = crate::state::Track::new("Perc".to_string(), 0.0, 2, 2, 0, 0);
        perc.is_folder = true;
        perc.parent_track = Some("Drums".to_string());
        state.tracks.push(perc);
        let mut kick = crate::state::Track::new("Kick".to_string(), 0.0, 1, 1, 0, 0);
        kick.parent_track = Some("Perc".to_string());
        state.tracks.push(kick);
        state
            .plugin_graphs_by_track
            .insert("Drums".to_string(), (vec![], vec![]));
        state
            .plugin_graphs_by_track
            .insert("Perc".to_string(), (vec![], vec![]));
        state
            .plugin_graphs_by_track
            .insert("Kick".to_string(), (vec![], vec![]));
    }

    let _task = app.save_track_as_template("Drums", template_path.to_string_lossy().to_string());

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    let track_json_path = template_path.join("track.json");
    assert!(
        track_json_path.exists(),
        "nested folder template save should write track.json"
    );
    let saved: serde_json::Value = serde_json::from_reader(std::io::BufReader::new(
        fs::File::open(&track_json_path).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        saved["track"]["is_folder"].as_bool(),
        Some(true),
        "root track should be marked as folder"
    );
    let children = saved["children"]
        .as_array()
        .expect("children array expected");
    assert_eq!(children.len(), 1);
    let perc = &children[0];
    assert_eq!(
        perc["track"]["name"].as_str(),
        Some("Perc"),
        "nested folder child should be saved"
    );
    assert_eq!(
        perc["track"]["is_folder"].as_bool(),
        Some(true),
        "nested folder child should keep is_folder flag"
    );
    let nested_children = perc["children"]
        .as_array()
        .expect("nested children array expected");
    assert_eq!(nested_children.len(), 1);
    assert_eq!(
        nested_children[0]["track"]["name"].as_str(),
        Some("Kick"),
        "deeply nested track should be saved"
    );
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn complete_pending_save_uses_original_folder_track_name() {
    use std::{
        fs,
        sync::LazyLock,
        sync::Mutex,
        time::{SystemTime, UNIX_EPOCH},
    };

    static GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
    let _guard = GUARD.lock().expect("lock guard");
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_home =
        std::env::temp_dir().join(format!("maolan_complete_pending_save_folder_{unique}"));
    let template_path = temp_home.join(".config/maolan/daw/track_templates/Drums");

    let old_home = std::env::var("HOME").ok();
    unsafe {
        std::env::set_var("HOME", &temp_home);
    }

    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let mut folder = crate::state::Track::new("Drums".to_string(), 0.0, 2, 2, 0, 0);
        folder.is_folder = true;
        state.tracks.push(folder);
        let mut kick = crate::state::Track::new("Kick".to_string(), 0.0, 1, 1, 0, 0);
        kick.parent_track = Some("Drums".to_string());
        state.tracks.push(kick);
        state
            .plugin_graphs_by_track
            .insert("Drums".to_string(), (vec![], vec![]));
        state
            .plugin_graphs_by_track
            .insert("Kick".to_string(), (vec![], vec![]));
    }

    // Simulate the last pending response arriving for a child track.
    app.pending.pending_save_path = Some(template_path.to_string_lossy().to_string());
    app.pending.pending_save_track_name = Some("Drums".to_string());
    app.pending.pending_save_tracks.clear();
    app.pending.pending_save_clap_tracks.clear();
    app.pending.pending_save_clap_clips.clear();
    app.pending.pending_save_is_template = false;

    let _task = app.complete_pending_save("Kick");

    if let Some(home) = old_home {
        unsafe {
            std::env::set_var("HOME", home);
        }
    } else {
        unsafe {
            std::env::remove_var("HOME");
        }
    }

    let track_json_path = template_path.join("track.json");
    assert!(
        track_json_path.exists(),
        "folder template save should write track.json"
    );
    let saved: serde_json::Value = serde_json::from_reader(std::io::BufReader::new(
        fs::File::open(&track_json_path).unwrap(),
    ))
    .unwrap();
    assert_eq!(
        saved["track"]["name"].as_str(),
        Some("Drums"),
        "saved template should be the original folder track, not the last child response"
    );
    assert_eq!(
        saved["track"]["is_folder"].as_bool(),
        Some(true),
        "saved folder template should keep is_folder flag"
    );
    let _ = fs::remove_dir_all(&temp_home);
}

#[test]
fn basic_pitch_onsets_move_to_shared_leading_edge() {
    let make_note = |pitch: u8| basic_pitch::NoteEvent {
        start_frame: 5,
        end_frame: 7,
        start_s: basic_pitch::notes::frame_to_time(5),
        end_s: basic_pitch::notes::frame_to_time(7),
        pitch,
        amplitude: 0.9,
        pitch_bends: Some(vec![0, 0]),
    };
    let mut ambiguous = make_note(48);
    ambiguous.start_frame = 6;
    ambiguous.end_frame = 8;
    ambiguous.start_s = basic_pitch::notes::frame_to_time(6);
    ambiguous.end_s = basic_pitch::notes::frame_to_time(8);
    let notes = vec![make_note(36), make_note(43), ambiguous];
    let mut onset = basic_pitch::Posteriorgram::zeros(9, 88);
    for (pitch, activations) in [
        (36_u8, [0.2, 0.2, 0.2, 0.4, 0.5, 0.8, 0.8]),
        (43, [0.4, 0.4, 0.42, 0.46, 0.55, 0.75, 0.75]),
        (48, [0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]),
    ] {
        for (frame, activation) in activations.into_iter().enumerate() {
            onset.as_mut_slice()[frame * 88 + usize::from(pitch) - 21] = activation;
        }
    }

    let refined = Maolan::refine_basic_pitch_onsets(&notes, &onset);
    assert_eq!(refined[0].start_s, basic_pitch::notes::frame_to_time(3));
    assert_eq!(refined[1].start_s, basic_pitch::notes::frame_to_time(3));
    assert_eq!(refined[2].start_s, basic_pitch::notes::frame_to_time(6));
    assert_eq!(refined[0].start_frame, 5);

    let points = Maolan::basic_pitch_notes_to_pitch_points(&refined, 22_050, 22_050);
    let expected_start = (basic_pitch::notes::frame_to_time(3) * 22_050.0).round() as usize;
    assert_eq!(points[0].start_sample, expected_start);
    assert_eq!(points[2].start_sample, expected_start);
    assert!(points[0].length_samples > 256);
}

#[test]
fn basic_pitch_recovers_shared_chord_onset_after_late_low_note() {
    let notes = [(36_u8, 16_usize, 44_usize), (43, 5, 20), (48, 7, 24)]
        .into_iter()
        .map(|(pitch, start_frame, end_frame)| basic_pitch::NoteEvent {
            start_frame,
            end_frame,
            start_s: basic_pitch::notes::frame_to_time(start_frame),
            end_s: basic_pitch::notes::frame_to_time(end_frame),
            pitch,
            amplitude: 0.9,
            pitch_bends: Some(vec![0; end_frame - start_frame]),
        })
        .collect::<Vec<_>>();
    let activations = [
        [
            0.45886123, 0.50511956, 0.5484187, 0.6017425, 0.6374544, 0.6503337, 0.62539965,
            0.5810927, 0.5513992, 0.5604535, 0.58099365, 0.5716518, 0.5401318, 0.52726406,
            0.5283949, 0.53412616, 0.5430833, 0.48393053, 0.39295423, 0.32106158, 0.26249787,
            0.2589466, 0.29561734, 0.3822917, 0.47388116, 0.49943852, 0.430851, 0.37494558,
            0.40402317, 0.40616235,
        ],
        [
            0.4033615, 0.44189212, 0.36890605, 0.34410965, 0.42223436, 0.50327075, 0.4786069,
            0.3988881, 0.35837394, 0.3589801, 0.35118723, 0.31291336, 0.25885797, 0.23131451,
            0.21936983, 0.24870208, 0.2779265, 0.27297765, 0.24035436, 0.22811031, 0.21910113,
            0.2161403, 0.23849076, 0.26715463, 0.28112838, 0.30148157, 0.27819937, 0.22931471,
            0.18973544, 0.196881,
        ],
        [
            0.45426053,
            0.525907,
            0.51436424,
            0.50222296,
            0.50861627,
            0.5483889,
            0.5942876,
            0.6050763,
            0.49977255,
            0.40090787,
            0.33306414,
            0.43120188,
            0.56826985,
            0.6787852,
            0.69954336,
            0.6440362,
            0.5862059,
            0.5339699,
            0.38048765,
            0.21086842,
            0.118462026,
            0.10440752,
            0.1734238,
            0.36674184,
            0.5338888,
            0.53064704,
            0.39180675,
            0.28420353,
            0.29371294,
            0.26534808,
        ],
    ];
    let mut onset = basic_pitch::Posteriorgram::zeros(45, 88);
    for (note, values) in notes.iter().zip(activations) {
        let bin = usize::from(note.pitch - basic_pitch::constants::MIDI_OFFSET);
        for (frame, activation) in values.into_iter().enumerate() {
            onset.as_mut_slice()[frame * 88 + bin] = activation;
        }
    }

    let refined = Maolan::refine_basic_pitch_onsets(&notes, &onset);
    let shared_start = basic_pitch::notes::frame_to_time(5);
    assert!(refined.iter().all(|note| note.start_s == shared_start));
    assert_eq!(
        refined
            .iter()
            .map(|note| note.start_frame)
            .collect::<Vec<_>>(),
        vec![16, 5, 7]
    );
}

#[test]
fn basic_pitch_chord_frames_remain_separate_notes() {
    let notes = [36, 43, 48]
        .into_iter()
        .map(|pitch| basic_pitch::NoteEvent {
            start_frame: 0,
            end_frame: 3,
            start_s: 0.0,
            end_s: basic_pitch::notes::frame_to_time(3),
            pitch,
            amplitude: 0.9,
            pitch_bends: Some(vec![0, 3, -3]),
        })
        .collect::<Vec<_>>();
    let raw_points = Maolan::basic_pitch_notes_to_pitch_points(&notes, 48_000, 48_000);
    assert_eq!(raw_points.len(), 9);

    let mut data = crate::state::PitchCorrectionData {
        track_idx: "guitar".to_string(),
        clip_index: 0,
        clip_name: "chord.wav".to_string(),
        clip_length_samples: 48_000,
        frame_likeness: 1.0,
        raw_points,
        points: Vec::new(),
    };
    Maolan::regroup_pitch_correction_frames(&mut data, 1.0);

    assert_eq!(data.points.len(), 3);
    let mut pitches = data
        .points
        .iter()
        .map(|point| point.detected_midi_pitch.round() as u8)
        .collect::<Vec<_>>();
    pitches.sort_unstable();
    assert_eq!(pitches, vec![36, 43, 48]);
    assert_eq!(
        data.points
            .iter()
            .map(|point| point.note_id)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        3
    );
}

#[test]
fn pitch_correction_midi_export_writes_note_events() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("maolan_pitch_export_{unique}.mid"));
    let points = vec![PitchCorrectionPoint {
        layer_id: None,
        note_id: None,
        start_sample: 0,
        length_samples: 48_000,
        detected_midi_pitch: 60.2,
        target_midi_pitch: 64.0,
        clarity: 0.75,
    }];

    let written =
        Maolan::write_pitch_correction_midi_file(&path, 48_000, &points, &[], 1.0).unwrap();
    assert_eq!(written, 1);

    let bytes = std::fs::read(&path).unwrap();
    let smf = midly::Smf::parse(&bytes).unwrap();
    let midi_events = smf.tracks[0]
        .iter()
        .filter_map(|event| match event.kind {
            midly::TrackEventKind::Midi { message, .. } => Some(message),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(matches!(
        midi_events.as_slice(),
        [
            midly::MidiMessage::NoteOn { key, .. },
            midly::MidiMessage::NoteOff { key: off_key, .. }
        ] if key.as_int() == 64 && off_key.as_int() == 64
    ));

    let _ = std::fs::remove_file(path);
}

#[test]
fn pitch_correction_midi_export_writes_contour_pitch_bend() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("maolan_pitch_bend_{unique}.mid"));
    let points = vec![PitchCorrectionPoint {
        layer_id: None,
        note_id: None,
        start_sample: 0,
        length_samples: 48_000,
        detected_midi_pitch: 60.2,
        target_midi_pitch: 64.0,
        clarity: 1.0,
    }];
    let raw_points = vec![
        PitchCorrectionPoint {
            start_sample: 0,
            ..points[0].clone()
        },
        PitchCorrectionPoint {
            start_sample: 48_000,
            detected_midi_pitch: 60.4,
            ..points[0].clone()
        },
    ];

    Maolan::write_pitch_correction_midi_file(&path, 48_000, &points, &raw_points, 0.5).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let smf = midly::Smf::parse(&bytes).unwrap();
    let bends = smf.tracks[0]
        .iter()
        .filter_map(|event| match event.kind {
            midly::TrackEventKind::Midi {
                message: midly::MidiMessage::PitchBend { bend },
                ..
            } => Some(bend.as_int()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bends, vec![0, 410]);
    let _ = std::fs::remove_file(path);
}

#[test]
fn content_kind_switch_updates_track_and_reselects_ai_detector() {
    let mut app = app_with_layered_clip();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let track = &mut state.tracks[0];
        track.pitch_content_kind = maolan_engine::message::PitchContentKind::Instrument;
        let clip = &mut track.audio.clips[0];
        clip.layers.clear();
        clip.layer_manifest = None;
        clip.content_kind = maolan_engine::message::PitchContentKind::Instrument;
        clip.pitch_correction_detector =
            maolan_engine::message::PitchCorrectionDetector::BasicPitch;
        track.audio.clips.push(AudioClip {
            name: "audio/second.wav".to_string(),
            content_kind: maolan_engine::message::PitchContentKind::Instrument,
            ..AudioClip::default()
        });
    }

    let _ = app.update(crate::message::Message::PitchCorrectionContentKindChanged(
        maolan_engine::message::PitchContentKind::Vocal,
    ));

    let state = app.state.read().expect("state lock poisoned");
    let track = &state.tracks[0];
    assert_eq!(
        track.pitch_content_kind,
        maolan_engine::message::PitchContentKind::Vocal
    );
    assert!(
        track
            .audio
            .clips
            .iter()
            .all(|clip| clip.content_kind == maolan_engine::message::PitchContentKind::Vocal)
    );
    assert_eq!(
        track.audio.clips[0].pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::Neural
    );
}

#[test]
fn content_kind_response_updates_track_and_all_audio_clips() {
    let mut app = app_with_layered_clip();
    app.state.write().expect("state lock poisoned").tracks[0]
        .audio
        .clips
        .push(AudioClip {
            name: "audio/second.wav".to_string(),
            ..AudioClip::default()
        });

    let _ = app.update(crate::message::Message::Response(Ok(
        Action::TrackSetContentKind {
            track_name: "track".to_string(),
            content_kind: maolan_engine::message::PitchContentKind::Instrument,
        },
    )));

    let state = app.state.read().expect("state lock poisoned");
    let track = &state.tracks[0];
    assert_eq!(
        track.pitch_content_kind,
        maolan_engine::message::PitchContentKind::Instrument
    );
    assert!(
        track
            .audio
            .clips
            .iter()
            .all(|clip| clip.content_kind == maolan_engine::message::PitchContentKind::Instrument)
    );
}

#[test]
fn instrument_ai_detector_uses_basic_pitch() {
    let mut app = app_with_layered_clip();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        let clip = &mut state.tracks[0].audio.clips[0];
        clip.layers.clear();
        clip.layer_manifest = None;
        clip.content_kind = maolan_engine::message::PitchContentKind::Instrument;
        clip.pitch_correction_detector = maolan_engine::message::PitchCorrectionDetector::Classic;
    }

    let _ = app.update(crate::message::Message::PitchCorrectionDetectorChanged(
        maolan_engine::message::PitchCorrectionDetector::Neural,
    ));

    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(
        state.tracks[0].audio.clips[0].pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::BasicPitch
    );
}

#[test]
fn leaving_choir_detector_detaches_singer_layers() {
    let mut app = app_with_layered_clip();

    let _ = app.update(crate::message::Message::PitchCorrectionDetectorChanged(
        maolan_engine::message::PitchCorrectionDetector::Classic,
    ));

    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert!(clip.layers.is_empty());
    assert!(clip.layer_manifest.is_none());
    assert_eq!(
        clip.pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::Classic
    );
}

#[test]
fn choir_to_ai_preserves_instrument_pitch_detection() {
    let mut app = Maolan::default();
    let mut track = Track::new("track".to_string(), 1.0, 1, 1, 0, 0);
    track.audio.clips.push(AudioClip {
        id: "source-id".to_string(),
        name: "audio/source.wav".to_string(),
        length: 48_000,
        content_kind: maolan_engine::message::PitchContentKind::Instrument,
        ..AudioClip::default()
    });
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);

    let _ = app.finish_vespa_separation(
        crate::message::ClipVespaSeparationRequest {
            track_idx: "track".to_string(),
            clip_idx: 0,
            clip_name: "audio/source.wav".to_string(),
            start: 0,
        },
        Ok((
            sample_vespa_manifest(),
            std::path::PathBuf::from("/tmp/choir"),
        )),
    );
    let _ = app.update(crate::message::Message::PitchCorrectionDetectorChanged(
        maolan_engine::message::PitchCorrectionDetector::Neural,
    ));

    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert!(clip.layers.is_empty());
    assert_eq!(
        clip.content_kind,
        maolan_engine::message::PitchContentKind::Instrument
    );
    assert_eq!(
        clip.pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::BasicPitch
    );
}

#[test]
fn layered_resynth_result_is_saved_on_singer_layer() {
    let mut app = app_with_layered_clip();

    let _ = app.update(
        crate::message::Message::ClipPitchCorrectionResynthFinished {
            track_idx: "track".to_string(),
            clip_index: 0,
            clip_name: "choir.wav".to_string(),
            clip_start: 0,
            result: Ok(vec![(
                Some("voice-0".to_string()),
                "pitch/voice-0.wav".to_string(),
                48_000,
            )]),
        },
    );

    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert_eq!(
        clip.pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::Vespa
    );
    assert!(clip.pitch_correction_preview_name.is_none());
    assert_eq!(
        clip.layers[0].clip.pitch_correction_preview_name.as_deref(),
        Some("pitch/voice-0.wav")
    );
    assert!(clip.layers[1].clip.pitch_correction_preview_name.is_none());
}

#[test]
fn shift_corrector_clears_all_layer_previews() {
    let mut app = app_with_layered_clip();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.pitch_correction_mode = maolan_engine::message::PitchCorrectionMode::Resynth;
        let clip = &mut state.tracks[0].audio.clips[0];
        clip.pitch_correction_mode = maolan_engine::message::PitchCorrectionMode::Resynth;
        clip.pitch_correction_preview_name = Some("pitch/parent.wav".to_string());
        clip.layers[0].clip.pitch_correction_preview_name = Some("pitch/voice.wav".to_string());
    }

    let _ = app.update(crate::message::Message::PitchCorrectionModeChanged(
        maolan_engine::message::PitchCorrectionMode::Shift,
    ));

    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert_eq!(
        clip.pitch_correction_mode,
        maolan_engine::message::PitchCorrectionMode::Shift
    );
    assert!(clip.pitch_correction_preview_name.is_none());
    assert!(
        clip.layers
            .iter()
            .all(|layer| layer.clip.pitch_correction_preview_name.is_none())
    );
}

#[test]
fn pitch_correction_choices_round_trip_through_clip_data() {
    for detector in [
        maolan_engine::message::PitchCorrectionDetector::Classic,
        maolan_engine::message::PitchCorrectionDetector::Neural,
        maolan_engine::message::PitchCorrectionDetector::BasicPitch,
        maolan_engine::message::PitchCorrectionDetector::Vespa,
    ] {
        let clip = AudioClip {
            name: "clip.wav".to_string(),
            length: 48_000,
            pitch_correction_detector: detector,
            pitch_correction_mode: maolan_engine::message::PitchCorrectionMode::Resynth,
            ..AudioClip::default()
        };
        let data = Maolan::audio_clip_to_data(&clip);
        let json = serde_json::to_string(&data).expect("serialize clip");
        let data: maolan_engine::message::AudioClipData =
            serde_json::from_str(&json).expect("deserialize clip");
        let restored = Maolan::audio_clip_from_data(&data, 48_000, 48_000);

        assert_eq!(restored.pitch_correction_detector, detector);
        assert_eq!(
            restored.pitch_correction_mode,
            maolan_engine::message::PitchCorrectionMode::Resynth
        );
    }
}

#[test]
fn finishing_choir_with_ai_corrector_starts_layered_render() {
    let mut app = Maolan {
        session_dir: Some(std::path::PathBuf::new()),
        ..Maolan::default()
    };
    let mut track = Track::new("track".to_string(), 1.0, 1, 1, 0, 0);
    track.audio.clips.push(AudioClip {
        id: "source-id".to_string(),
        name: "audio/source.wav".to_string(),
        length: 48_000,
        pitch_correction_mode: maolan_engine::message::PitchCorrectionMode::Resynth,
        ..AudioClip::default()
    });
    app.state
        .write()
        .expect("state lock poisoned")
        .tracks
        .push(track);

    let _ = app.finish_vespa_separation(
        crate::message::ClipVespaSeparationRequest {
            track_idx: "track".to_string(),
            clip_idx: 0,
            clip_name: "audio/source.wav".to_string(),
            start: 0,
        },
        Ok((
            sample_vespa_manifest(),
            std::path::PathBuf::from("/tmp/choir"),
        )),
    );

    assert!(app.generate.resynth_render_in_progress);
    let state = app.state.read().expect("state lock poisoned");
    let clip = &state.tracks[0].audio.clips[0];
    assert_eq!(
        clip.pitch_correction_mode,
        maolan_engine::message::PitchCorrectionMode::Resynth
    );
    assert_eq!(
        clip.pitch_correction_detector,
        maolan_engine::message::PitchCorrectionDetector::Vespa
    );
}
