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

    let _ = app.update(crate::message::Message::ClipSeparateVespa {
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
fn pitch_correction_midi_export_writes_note_events() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let path = std::env::temp_dir().join(format!("maolan_pitch_export_{unique}.mid"));
    let points = vec![PitchCorrectionPoint {
        layer_id: None,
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
