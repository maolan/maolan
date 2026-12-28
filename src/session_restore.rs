#[path = "cli/plugin_support.rs"]
pub mod plugin_support;

use maolan_engine::{
    clap::ClapPluginInfo,
    kind::Kind,
    message::{
        Action, AudioClipData, DEFAULT_FADE_SAMPLES, GlobalMidiLearnTarget, MidiClipData,
        MidiLearnBinding, PitchCorrectionPointData, TrackMidiLearnTarget, clamp_fade_samples,
    },
    plugins::scan_plugins,
    vst3::Vst3PluginInfo,
};
use serde_json::Value;
use std::{collections::BTreeSet, fs::File, io::BufReader, path::Path};

struct SavedConnection {
    from_track: String,
    from_port: usize,
    to_track: String,
    to_port: usize,
    kind: Kind,
}

pub fn load_session_restore_actions(
    session_dir: &Path,
    branch: &str,
) -> Result<Vec<Action>, String> {
    let session = load_session_json(session_dir, branch)?;
    load_session_restore_actions_from_value(session_dir, &session)
}

fn load_session_restore_actions_from_value(
    session_dir: &Path,
    session: &Value,
) -> Result<Vec<Action>, String> {
    let mut actions = vec![
        Action::BeginSessionRestore,
        Action::SetSessionPath(session_dir.to_string_lossy().to_string()),
        Action::SetGlobalMidiLearnBinding {
            target: GlobalMidiLearnTarget::PlayPause,
            binding: None,
        },
        Action::SetGlobalMidiLearnBinding {
            target: GlobalMidiLearnTarget::Stop,
            binding: None,
        },
        Action::SetGlobalMidiLearnBinding {
            target: GlobalMidiLearnTarget::RecordToggle,
            binding: None,
        },
    ];

    if let Some(global_ml) = session.get("midi_learn_global").and_then(Value::as_object) {
        push_global_binding(
            &mut actions,
            GlobalMidiLearnTarget::PlayPause,
            global_ml.get("play_pause"),
        );
        push_global_binding(
            &mut actions,
            GlobalMidiLearnTarget::Stop,
            global_ml.get("stop"),
        );
        push_global_binding(
            &mut actions,
            GlobalMidiLearnTarget::RecordToggle,
            global_ml.get("record_toggle"),
        );
    }

    if let Some(transport) = session.get("transport") {
        let loop_range = parse_optional_range(transport.get("loop_range_samples"))?;
        let punch_range = parse_optional_range(transport.get("punch_range_samples"))?;
        let loop_enabled = transport
            .get("loop_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let punch_enabled = transport
            .get("punch_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tempo = transport
            .get("tempo")
            .and_then(Value::as_f64)
            .unwrap_or(120.0);
        let numerator = transport
            .get("time_signature_num")
            .and_then(Value::as_u64)
            .unwrap_or(4) as u16;
        let denominator = transport
            .get("time_signature_denom")
            .and_then(Value::as_u64)
            .unwrap_or(4) as u16;
        actions.push(Action::SetLoopRange(loop_range));
        actions.push(Action::SetLoopEnabled(loop_enabled));
        actions.push(Action::SetPunchRange(punch_range));
        actions.push(Action::SetPunchEnabled(punch_enabled));
        actions.push(Action::SetTempo(tempo));
        actions.push(Action::SetTimeSignature {
            numerator,
            denominator,
        });
    }

    let tracks = session
        .get("tracks")
        .and_then(Value::as_array)
        .ok_or_else(|| "Session is missing 'tracks' array".to_string())?;

    let mut valid_track_names = BTreeSet::new();
    for track in tracks {
        if let Some(name) = track.get("name").and_then(Value::as_str) {
            valid_track_names.insert(name.to_string());
        }
        push_track_restore_actions(&mut actions, track)?;
    }

    let clap_plugins = scan_plugins::<ClapPluginInfo>("clap").unwrap_or_default();
    let vst3_plugins = scan_plugins::<Vst3PluginInfo>("vst3").unwrap_or_default();
    #[cfg(target_os = "macos")]
    let au_plugins = scan_plugins::<maolan_engine::au::AuPluginInfo>("au").unwrap_or_default();
    #[cfg(not(target_os = "macos"))]
    let au_plugins = Vec::new();
    let graph_actions = crate::session_restore::plugin_support::load_session_graph_restore_actions(
        session,
        &valid_track_names,
        &clap_plugins,
        &vst3_plugins,
        &au_plugins,
    )?;
    actions.extend(graph_actions);
    let enabled = session["iodelay"]["enabled"].as_bool().unwrap_or(false);
    let gain = session["iodelay"]["gain"].as_f64().unwrap_or(1.0) as f32;
    actions.push(Action::IoDelayConfigure { enabled, gain });
    if enabled {
        let mut measurement_ids = session["iodelay"]["measurements"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|measurement| measurement["id"].as_u64())
            .collect::<Vec<_>>();
        if measurement_ids.is_empty()
            && (session["iodelay"]["measurement_added"]
                .as_bool()
                .unwrap_or(false)
                || session["connections"]
                    .as_array()
                    .is_some_and(|connections| {
                        connections.iter().any(|connection| {
                            connection["to_track"].as_str().is_some_and(|target| {
                                target == "iodelay" || target.starts_with("iodelay:measurement:")
                            })
                        })
                    }))
        {
            measurement_ids.push(0);
        }
        measurement_ids.sort_unstable();
        measurement_ids.dedup();
        actions.extend(measurement_ids.into_iter().map(|measurement_id| {
            Action::IoDelayAddMeasurement {
                measurement_id,
                gain,
            }
        }));
    }
    let connection_start = actions.len();
    push_connection_restore_actions(&mut actions, session.get("connections"))?;
    if !enabled {
        let mut connection_actions = actions.split_off(connection_start);
        connection_actions.retain(|action| {
            !matches!(action,
            Action::Connect { from_track, to_track, .. }
                if from_track == "iodelay"
                    || from_track.starts_with("iodelay:measurement:")
                    || to_track == "iodelay"
                    || to_track.starts_with("iodelay:measurement:"))
        });
        actions.extend(connection_actions);
    }

    actions.push(Action::EndSessionRestore);
    Ok(actions)
}

fn load_session_json(session_dir: &Path, branch: &str) -> Result<Value, String> {
    let session_path = session_dir.join(format!("{}.json", branch));
    let file = File::open(&session_path)
        .map_err(|err| format!("Failed to open {}: {err}", session_path.display()))?;
    let reader = BufReader::new(file);
    serde_json::from_reader(reader)
        .map_err(|err| format!("Failed to parse {}: {err}", session_path.display()))
}

fn push_global_binding(
    actions: &mut Vec<Action>,
    target: GlobalMidiLearnTarget,
    value: Option<&Value>,
) {
    let binding = value
        .cloned()
        .and_then(|value| serde_json::from_value::<Option<MidiLearnBinding>>(value).ok())
        .flatten();
    if let Some(binding) = binding {
        actions.push(Action::SetGlobalMidiLearnBinding {
            target,
            binding: Some(binding),
        });
    }
}

fn parse_optional_range(value: Option<&Value>) -> Result<Option<(usize, usize)>, String> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let arr = value
        .as_array()
        .ok_or_else(|| "Transport range must be an array".to_string())?;
    if arr.len() != 2 {
        return Err("Transport range must have exactly two values".to_string());
    }
    let start = arr[0]
        .as_u64()
        .ok_or_else(|| "Transport range start must be an unsigned integer".to_string())?
        as usize;
    let end = arr[1]
        .as_u64()
        .ok_or_else(|| "Transport range end must be an unsigned integer".to_string())?
        as usize;
    if end <= start {
        return Err("Transport range end must be greater than start".to_string());
    }
    Ok(Some((start, end)))
}

fn push_track_restore_actions(actions: &mut Vec<Action>, track: &Value) -> Result<(), String> {
    let name = get_required_str(track, "name")?.to_string();
    let audio = track
        .get("audio")
        .ok_or_else(|| format!("Track '{name}' is missing audio section"))?;
    let midi = track
        .get("midi")
        .ok_or_else(|| format!("Track '{name}' is missing midi section"))?;

    let audio_ins = get_required_usize(audio, "ins", &name)?;
    let audio_outs = get_required_usize(audio, "outs", &name)?;
    let midi_ins = get_required_usize(midi, "ins", &name)?;
    let midi_outs = get_required_usize(midi, "outs", &name)?;
    let primary_audio_ins = track
        .get("primary_audio_ins")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(audio_ins);
    let primary_audio_outs = track
        .get("primary_audio_outs")
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .unwrap_or(audio_outs);

    let folder = track
        .get("is_folder")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mixosc_addr = track
        .get("mixosc_addr")
        .and_then(Value::as_str)
        .map(String::from);
    actions.push(Action::AddTrack {
        name: name.clone(),
        audio_ins: primary_audio_ins.min(audio_ins),
        midi_ins,
        audio_outs: primary_audio_outs.min(audio_outs),
        midi_outs,
        folder,
        mixosc_addr,
    });
    if track.get("pitch_content_kind").is_some() {
        actions.push(Action::TrackSetContentKind {
            track_name: name.clone(),
            content_kind: match track.get("pitch_content_kind").and_then(Value::as_str) {
                Some("vocal") => maolan_engine::message::PitchContentKind::Vocal,
                _ => maolan_engine::message::PitchContentKind::Instrument,
            },
        });
    }
    for _ in primary_audio_ins.min(audio_ins)..audio_ins {
        actions.push(Action::TrackAddAudioInput(name.clone()));
    }
    for _ in primary_audio_outs.min(audio_outs)..audio_outs {
        actions.push(Action::TrackAddAudioOutput(name.clone()));
    }

    let input_samples = track
        .get("extra_input_latency_samples")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let output_samples = track
        .get("extra_output_latency_samples")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    if input_samples != 0 || output_samples != 0 {
        actions.push(Action::TrackSetExtraLatency {
            track_name: name.clone(),
            input_samples,
            output_samples,
        });
    }

    push_optional_f32(actions, track, "level", |value| {
        Action::TrackLevel(name.clone(), value)
    });
    push_optional_f32(actions, track, "balance", |value| {
        Action::TrackBalance(name.clone(), value)
    });
    push_optional_toggle(actions, track, "armed", || {
        Action::TrackToggleArm(name.clone())
    });
    push_optional_toggle(actions, track, "muted", || {
        Action::TrackToggleMute(name.clone())
    });
    push_optional_toggle(actions, track, "phase_inverted", || {
        Action::TrackTogglePhase(name.clone())
    });
    push_optional_toggle(actions, track, "soloed", || {
        Action::TrackToggleSolo(name.clone())
    });
    push_optional_toggle(actions, track, "is_master", || {
        Action::TrackToggleMaster(name.clone())
    });
    if folder {
        actions.push(Action::TrackSetFolder {
            track_name: name.clone(),
            is_folder: true,
        });
    }
    if let Some(parent_name) = track.get("parent_track").and_then(Value::as_str) {
        actions.push(Action::TrackSetParent {
            track_name: name.clone(),
            parent_name: Some(parent_name.to_string()),
        });
    }
    if let Some(values) = track.get("input_monitor").and_then(Value::as_array) {
        for (lane, value) in values.iter().enumerate() {
            if value.as_bool().unwrap_or(false) {
                actions.push(Action::TrackToggleInputMonitor {
                    track_name: name.clone(),
                    lane,
                });
            }
        }
    } else {
        push_optional_toggle(actions, track, "input_monitor", || {
            Action::TrackToggleInputMonitor {
                track_name: name.clone(),
                lane: 0,
            }
        });
    }
    if let Some(values) = track.get("disk_monitor").and_then(Value::as_array) {
        for (lane, value) in values.iter().enumerate() {
            if !value.as_bool().unwrap_or(true) {
                actions.push(Action::TrackToggleDiskMonitor {
                    track_name: name.clone(),
                    lane,
                });
            }
        }
    } else if matches!(
        track.get("disk_monitor").and_then(Value::as_bool),
        Some(false)
    ) {
        actions.push(Action::TrackToggleDiskMonitor {
            track_name: name.clone(),
            lane: 0,
        });
    }
    if let Some(values) = track.get("midi_input_monitor").and_then(Value::as_array) {
        for (lane, value) in values.iter().enumerate() {
            if value.as_bool().unwrap_or(false) {
                actions.push(Action::TrackToggleMidiInputMonitor {
                    track_name: name.clone(),
                    lane,
                });
            }
        }
    }
    if let Some(values) = track.get("midi_disk_monitor").and_then(Value::as_array) {
        for (lane, value) in values.iter().enumerate() {
            if !value.as_bool().unwrap_or(true) {
                actions.push(Action::TrackToggleMidiDiskMonitor {
                    track_name: name.clone(),
                    lane,
                });
            }
        }
    }

    if let Some(channels) = track.get("midi_lane_channels").and_then(Value::as_array) {
        for (lane, channel) in channels.iter().enumerate() {
            actions.push(Action::TrackSetMidiLaneChannel {
                track_name: name.clone(),
                lane,
                channel: channel.as_u64().map(|value| value.min(15) as u8),
            });
        }
    }

    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::Volume,
        track.get("midi_learn_volume"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::Balance,
        track.get("midi_learn_balance"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::Mute,
        track.get("midi_learn_mute"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::Solo,
        track.get("midi_learn_solo"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::Arm,
        track.get("midi_learn_arm"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::InputMonitor,
        track.get("midi_learn_input_monitor"),
    );
    push_track_midi_binding(
        actions,
        &name,
        TrackMidiLearnTarget::DiskMonitor,
        track.get("midi_learn_disk_monitor"),
    );

    if let Some(audio_clips) = audio.get("clips").and_then(Value::as_array) {
        for clip in audio_clips {
            if clip
                .get("grouped_clips")
                .and_then(Value::as_array)
                .is_some_and(|children| !children.is_empty())
                || clip
                    .get("layers")
                    .and_then(Value::as_array)
                    .is_some_and(|layers| !layers.is_empty())
                || clip.get("content_kind").and_then(Value::as_str) == Some("vocal")
            {
                actions.push(Action::AddGroupedClip {
                    track_name: name.clone(),
                    kind: Kind::Audio,
                    audio_clip: Some(Box::new(parse_audio_clip_data(clip)?)),
                    midi_clip: None,
                });
            } else {
                let fade_enabled = clip
                    .get("fade_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let fade_in_samples = clamp_fade_samples(
                    fade_enabled,
                    clip.get("fade_in_samples")
                        .and_then(Value::as_u64)
                        .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
                );
                let fade_out_samples = clamp_fade_samples(
                    fade_enabled,
                    clip.get("fade_out_samples")
                        .and_then(Value::as_u64)
                        .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
                );
                actions.push(Action::AddClip {
                    clip_id: clip
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(maolan_engine::message::generate_clip_id),
                    name: clip
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    track_name: name.clone(),
                    start: clip.get("start").and_then(Value::as_u64).unwrap_or(0) as usize,
                    length: clip.get("length").and_then(Value::as_u64).unwrap_or(0) as usize,
                    offset: clip.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
                    input_channel: clip
                        .get("input_channel")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    muted: clip.get("muted").and_then(Value::as_bool).unwrap_or(false),
                    reversed: clip
                        .get("reversed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    groove: clip
                        .get("groove")
                        .and_then(|value| serde_json::from_value(value.clone()).ok()),
                    gain_db: clip.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    peaks_file: clip
                        .get("peaks_file")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    kind: Kind::Audio,
                    fade_enabled,
                    fade_in_samples,
                    fade_out_samples,
                    source_name: clip
                        .get("pitch_correction_source_name")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    source_offset: clip
                        .get("pitch_correction_source_offset")
                        .and_then(Value::as_u64)
                        .map(|value| value as usize),
                    source_length: clip
                        .get("pitch_correction_source_length")
                        .and_then(Value::as_u64)
                        .map(|value| value as usize),
                    preview_name: clip
                        .get("pitch_correction_preview_name")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    pitch_correction_points: parse_pitch_correction_points(clip),
                    pitch_correction_frame_likeness: clip
                        .get("pitch_correction_frame_likeness")
                        .and_then(Value::as_f64)
                        .map(|value| value as f32),
                    pitch_correction_inertia_ms: clip
                        .get("pitch_correction_inertia_ms")
                        .and_then(Value::as_u64)
                        .map(|value| value as u16),
                    pitch_correction_formant_compensation: clip
                        .get("pitch_correction_formant_compensation")
                        .and_then(Value::as_bool),
                    pitch_correction_detector: match clip
                        .get("pitch_correction_detector")
                        .and_then(Value::as_str)
                    {
                        Some("neural") => maolan_engine::message::PitchCorrectionDetector::Neural,
                        Some("basicpitch") => {
                            maolan_engine::message::PitchCorrectionDetector::BasicPitch
                        }
                        Some("vespa") => maolan_engine::message::PitchCorrectionDetector::Vespa,
                        _ => Default::default(),
                    },
                    pitch_correction_mode: match clip
                        .get("pitch_correction_mode")
                        .and_then(Value::as_str)
                    {
                        Some("resynth") => maolan_engine::message::PitchCorrectionMode::Resynth,
                        _ => Default::default(),
                    },
                    plugin_graph_json: clip
                        .get("plugin_graph_json")
                        .filter(|value| !value.is_null())
                        .cloned()
                        .or_else(|| Some(default_clip_plugin_graph_json(audio_ins, audio_outs))),
                });
            }
        }
    }

    if let Some(midi_clips) = midi.get("clips").and_then(Value::as_array) {
        for clip in midi_clips {
            if clip
                .get("grouped_clips")
                .and_then(Value::as_array)
                .is_some_and(|children| !children.is_empty())
            {
                actions.push(Action::AddGroupedClip {
                    track_name: name.clone(),
                    kind: Kind::MIDI,
                    audio_clip: None,
                    midi_clip: Some(parse_midi_clip_data(clip)?),
                });
            } else {
                let fade_enabled = clip
                    .get("fade_enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let fade_in_samples = clamp_fade_samples(
                    fade_enabled,
                    clip.get("fade_in_samples")
                        .and_then(Value::as_u64)
                        .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
                );
                let fade_out_samples = clamp_fade_samples(
                    fade_enabled,
                    clip.get("fade_out_samples")
                        .and_then(Value::as_u64)
                        .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
                );
                actions.push(Action::AddClip {
                    clip_id: clip
                        .get("id")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(maolan_engine::message::generate_clip_id),
                    name: clip
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    track_name: name.clone(),
                    start: clip.get("start").and_then(Value::as_u64).unwrap_or(0) as usize,
                    length: clip.get("length").and_then(Value::as_u64).unwrap_or(0) as usize,
                    offset: clip.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
                    input_channel: clip
                        .get("input_channel")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    muted: clip.get("muted").and_then(Value::as_bool).unwrap_or(false),
                    reversed: clip
                        .get("reversed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    groove: clip
                        .get("groove")
                        .and_then(|value| serde_json::from_value(value.clone()).ok()),
                    gain_db: clip.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    peaks_file: None,
                    kind: Kind::MIDI,
                    fade_enabled,
                    fade_in_samples,
                    fade_out_samples,
                    source_name: None,
                    source_offset: None,
                    source_length: None,
                    preview_name: None,
                    pitch_correction_points: vec![],
                    pitch_correction_frame_likeness: None,
                    pitch_correction_inertia_ms: None,
                    pitch_correction_formant_compensation: None,
                    pitch_correction_detector: match clip
                        .get("pitch_correction_detector")
                        .and_then(|v| v.as_str())
                    {
                        Some("neural") => maolan_engine::message::PitchCorrectionDetector::Neural,
                        Some("basicpitch") => {
                            maolan_engine::message::PitchCorrectionDetector::BasicPitch
                        }
                        Some("vespa") => maolan_engine::message::PitchCorrectionDetector::Vespa,
                        _ => Default::default(),
                    },
                    pitch_correction_mode: match clip
                        .get("pitch_correction_mode")
                        .and_then(Value::as_str)
                    {
                        Some("resynth") => maolan_engine::message::PitchCorrectionMode::Resynth,
                        _ => Default::default(),
                    },
                    plugin_graph_json: None,
                });
            }
        }
    }

    Ok(())
}

fn get_required_str<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing string field '{key}'"))
}

fn get_required_usize(value: &Value, key: &str, track_name: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .map(|value| value as usize)
        .ok_or_else(|| format!("Track '{track_name}' is missing numeric field '{key}'"))
}

fn push_optional_f32<F>(actions: &mut Vec<Action>, track: &Value, key: &str, build: F)
where
    F: FnOnce(f32) -> Action,
{
    if let Some(value) = track.get(key).and_then(Value::as_f64)
        && value.is_finite()
    {
        actions.push(build(value as f32));
    }
}

fn push_optional_toggle<F>(actions: &mut Vec<Action>, track: &Value, key: &str, build: F)
where
    F: FnOnce() -> Action,
{
    if track.get(key).and_then(Value::as_bool).unwrap_or(false) {
        actions.push(build());
    }
}

fn push_track_midi_binding(
    actions: &mut Vec<Action>,
    track_name: &str,
    target: TrackMidiLearnTarget,
    value: Option<&Value>,
) {
    let binding = value
        .cloned()
        .and_then(|value| serde_json::from_value::<Option<MidiLearnBinding>>(value).ok())
        .flatten();
    if let Some(binding) = binding {
        actions.push(Action::TrackSetMidiLearnBinding {
            track_name: track_name.to_string(),
            target,
            binding: Some(binding),
        });
    }
}

fn parse_pitch_correction_points(clip: &Value) -> Vec<PitchCorrectionPointData> {
    clip.get("pitch_correction_points")
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .map(|point| PitchCorrectionPointData {
                    note_id: point.get("note_id").and_then(Value::as_u64),
                    start_sample: point
                        .get("start_sample")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    length_samples: point
                        .get("length_samples")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    detected_midi_pitch: point
                        .get("detected_midi_pitch")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32,
                    target_midi_pitch: point
                        .get("target_midi_pitch")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32,
                    clarity: point.get("clarity").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_audio_clip_data(clip: &Value) -> Result<AudioClipData, String> {
    let fade_enabled = clip
        .get("fade_enabled")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let fade_in_samples = clamp_fade_samples(
        fade_enabled,
        clip.get("fade_in_samples")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
    );
    let fade_out_samples = clamp_fade_samples(
        fade_enabled,
        clip.get("fade_out_samples")
            .and_then(Value::as_u64)
            .unwrap_or(DEFAULT_FADE_SAMPLES as u64) as usize,
    );
    let mut data = AudioClipData {
        id: clip
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(maolan_engine::message::generate_clip_id),
        name: clip
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        start: clip.get("start").and_then(Value::as_u64).unwrap_or(0) as usize,
        length: clip.get("length").and_then(Value::as_u64).unwrap_or(0) as usize,
        offset: clip.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        input_channel: clip
            .get("input_channel")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        muted: clip.get("muted").and_then(Value::as_bool).unwrap_or(false),
        reversed: clip
            .get("reversed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        groove: clip
            .get("groove")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        gain_db: clip.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        peaks_file: clip
            .get("peaks_file")
            .and_then(Value::as_str)
            .map(str::to_string),
        fade_enabled,
        fade_in_samples,
        fade_out_samples,
        preview_name: clip
            .get("pitch_correction_preview_name")
            .and_then(Value::as_str)
            .map(str::to_string),
        source_name: clip
            .get("pitch_correction_source_name")
            .and_then(Value::as_str)
            .map(str::to_string),
        source_offset: clip
            .get("pitch_correction_source_offset")
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        source_length: clip
            .get("pitch_correction_source_length")
            .and_then(Value::as_u64)
            .map(|value| value as usize),
        pitch_correction_points: parse_pitch_correction_points(clip),
        pitch_correction_frame_likeness: clip
            .get("pitch_correction_frame_likeness")
            .and_then(Value::as_f64)
            .map(|value| value as f32),
        pitch_correction_inertia_ms: clip
            .get("pitch_correction_inertia_ms")
            .and_then(Value::as_u64)
            .map(|value| value as u16),
        pitch_correction_formant_compensation: clip
            .get("pitch_correction_formant_compensation")
            .and_then(Value::as_bool),
        pitch_correction_detector: match clip
            .get("pitch_correction_detector")
            .and_then(Value::as_str)
        {
            Some("neural") => maolan_engine::message::PitchCorrectionDetector::Neural,
            Some("basicpitch") => maolan_engine::message::PitchCorrectionDetector::BasicPitch,
            Some("vespa") => maolan_engine::message::PitchCorrectionDetector::Vespa,
            _ => Default::default(),
        },
        pitch_correction_mode: match clip.get("pitch_correction_mode").and_then(Value::as_str) {
            Some("resynth") => maolan_engine::message::PitchCorrectionMode::Resynth,
            _ => Default::default(),
        },
        plugin_graph_json: clip
            .get("plugin_graph_json")
            .filter(|value| !value.is_null())
            .cloned(),
        grouped_clips: Vec::new(),
        layers: Vec::new(),
        content_kind: match clip.get("content_kind").and_then(Value::as_str) {
            Some("vocal") => maolan_engine::message::PitchContentKind::Vocal,
            _ => maolan_engine::message::PitchContentKind::Instrument,
        },
        layer_manifest: clip
            .get("layer_manifest")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
    };
    if let Some(children) = clip.get("grouped_clips").and_then(Value::as_array) {
        for child in children {
            data.grouped_clips.push(parse_audio_clip_data(child)?);
        }
    }
    if let Some(layers) = clip.get("layers").and_then(Value::as_array) {
        for layer in layers {
            let layer_clip = layer
                .get("clip")
                .ok_or_else(|| "layer is missing its audio clip".to_string())?;
            let data_layer = maolan_engine::message::AudioClipLayerData {
                id: layer
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: layer
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                role: layer
                    .get("role")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                color: layer
                    .get("color")
                    .and_then(Value::as_u64)
                    .map(|value| value as u32),
                kind: match layer.get("kind").and_then(Value::as_str) {
                    Some("harmony") => maolan_engine::message::AudioClipLayerKind::Harmony {
                        source_layer_id: layer
                            .get("source_layer_id")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    },
                    Some("residual") => maolan_engine::message::AudioClipLayerKind::Residual,
                    _ => maolan_engine::message::AudioClipLayerKind::Separated,
                },
                muted: layer.get("muted").and_then(Value::as_bool).unwrap_or(false),
                solo: layer.get("solo").and_then(Value::as_bool).unwrap_or(false),
                donor_point_indices: layer
                    .get("donor_point_indices")
                    .and_then(Value::as_array)
                    .map(|indices| {
                        indices
                            .iter()
                            .filter_map(Value::as_u64)
                            .map(|index| index as usize)
                            .collect()
                    })
                    .unwrap_or_default(),
                clip: parse_audio_clip_data(layer_clip)?,
            };
            data.layers.push(data_layer);
        }
    }
    Ok(data)
}

fn parse_midi_clip_data(clip: &Value) -> Result<MidiClipData, String> {
    let mut data = MidiClipData {
        id: clip
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(maolan_engine::message::generate_clip_id),
        name: clip
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        start: clip.get("start").and_then(Value::as_u64).unwrap_or(0) as usize,
        length: clip.get("length").and_then(Value::as_u64).unwrap_or(0) as usize,
        offset: clip.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize,
        input_channel: clip
            .get("input_channel")
            .and_then(Value::as_u64)
            .unwrap_or(0) as usize,
        muted: clip.get("muted").and_then(Value::as_bool).unwrap_or(false),
        reversed: clip
            .get("reversed")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        groove: clip
            .get("groove")
            .and_then(|value| serde_json::from_value(value.clone()).ok()),
        grouped_clips: Vec::new(),
    };
    if let Some(children) = clip.get("grouped_clips").and_then(Value::as_array) {
        for child in children {
            data.grouped_clips.push(parse_midi_clip_data(child)?);
        }
    }
    Ok(data)
}

fn default_clip_plugin_graph_json(audio_ins: usize, audio_outs: usize) -> Value {
    let ports = audio_ins.max(audio_outs).max(1);
    let mut connections = Vec::with_capacity(ports);
    for port in 0..ports {
        connections.push(serde_json::json!({
            "from_node": {"type": "track_input"},
            "from_port": port.min(audio_ins.saturating_sub(1)),
            "to_node": {"type": "track_output"},
            "to_port": port.min(audio_outs.saturating_sub(1)),
            "kind": "audio",
        }));
    }
    serde_json::json!({
        "plugins": [],
        "connections": connections,
    })
}

fn push_connection_restore_actions(
    actions: &mut Vec<Action>,
    connections: Option<&Value>,
) -> Result<(), String> {
    let Some(connections) = connections.and_then(Value::as_array) else {
        return Ok(());
    };
    let mut saved_connections = Vec::with_capacity(connections.len());
    for connection in connections {
        let kind = parse_kind(connection.get("kind"))
            .ok_or_else(|| "Failed to parse connection kind".to_string())?;
        let from_track = connection
            .get("from_track")
            .and_then(Value::as_str)
            .ok_or_else(|| "Connection is missing from_track".to_string())?
            .to_string();
        let to_track = connection
            .get("to_track")
            .and_then(Value::as_str)
            .ok_or_else(|| "Connection is missing to_track".to_string())?
            .to_string();
        let from_port = connection
            .get("from_port")
            .and_then(Value::as_u64)
            .ok_or_else(|| "Connection is missing from_port".to_string())?
            as usize;
        let to_port = connection
            .get("to_port")
            .and_then(Value::as_u64)
            .ok_or_else(|| "Connection is missing to_port".to_string())?
            as usize;
        saved_connections.push(SavedConnection {
            from_track,
            from_port,
            to_track,
            to_port,
            kind,
        });
    }
    let mut opened_midi_inputs = BTreeSet::new();
    let mut opened_midi_outputs = BTreeSet::new();
    for connection in &saved_connections {
        if let Some(device) = connection.from_track.strip_prefix("midi:hw:in:")
            && opened_midi_inputs.insert(device.to_string())
        {
            actions.push(Action::OpenMidiInputDevice(device.to_string()));
        }
        if let Some(device) = connection.to_track.strip_prefix("midi:hw:out:")
            && opened_midi_outputs.insert(device.to_string())
        {
            actions.push(Action::OpenMidiOutputDevice(device.to_string()));
        }
    }
    for connection in saved_connections {
        // Self-loops (e.g. Synth -> Synth) are rejected by the engine as
        // circular routing, so skip them during restore.
        if connection.from_track == connection.to_track {
            continue;
        }
        actions.push(Action::Connect {
            from_track: connection.from_track,
            from_port: connection.from_port,
            to_track: connection.to_track,
            to_port: connection.to_port,
            kind: connection.kind,
        });
    }
    Ok(())
}

fn parse_kind(value: Option<&Value>) -> Option<Kind> {
    match value.and_then(Value::as_str) {
        Some("audio") | Some("Audio") => Some(Kind::Audio),
        Some("midi") | Some("MIDI") => Some(Kind::MIDI),
        _ => None,
    }
}

#[cfg(test)]
mod iodelay_tests {
    use super::*;

    #[test]
    fn iodelay_restore_configures_before_routing_and_skips_hidden_routes() {
        for enabled in [false, true] {
            let session = serde_json::json!({
                "tracks": [], "iodelay": { "enabled": enabled, "gain": 2.5 },
                "connections": [
                    {"from_track": "iodelay", "from_port": 0,
                     "to_track": "hw:out", "to_port": 2, "kind": "Audio"},
                    {"from_track": "hw:in", "from_port": 7,
                     "to_track": "iodelay", "to_port": 0, "kind": "Audio"}
                ]
            });
            let actions = load_session_restore_actions_from_value(Path::new("/tmp"), &session)
                .expect("restore actions");
            let configure = actions
                .iter()
                .position(|action| {
                    matches!(action,
                Action::IoDelayConfigure { enabled: value, gain }
                    if *value == enabled && *gain == 2.5)
                })
                .expect("configure");
            let routes: Vec<_> = actions
                .iter()
                .enumerate()
                .filter(|(_, action)| {
                    matches!(action,
                Action::Connect { from_track, to_track, .. }
                    if from_track == "iodelay" || to_track == "iodelay")
                })
                .collect();
            assert_eq!(routes.len(), if enabled { 2 } else { 0 });
            assert!(routes.iter().all(|(index, _)| *index > configure));
        }
    }
}

#[cfg(test)]
mod fade_tests {
    use super::*;

    fn audio_clip_fades(actions: &[Action]) -> Vec<(bool, usize, usize)> {
        actions
            .iter()
            .filter_map(|action| match action {
                Action::AddClip {
                    kind: Kind::Audio,
                    fade_enabled,
                    fade_in_samples,
                    fade_out_samples,
                    ..
                } => Some((*fade_enabled, *fade_in_samples, *fade_out_samples)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn restore_clamps_enabled_fades_to_minimum() {
        let session = serde_json::json!({
            "tracks": [{
                "name": "t1",
                "audio": {"ins": 1, "outs": 1, "clips": [
                    {"name": "a.wav", "start": 0, "length": 1000,
                     "fade_enabled": true, "fade_in_samples": 10, "fade_out_samples": 960},
                    {"name": "b.wav", "start": 0, "length": 1000,
                     "fade_enabled": false, "fade_in_samples": 10, "fade_out_samples": 0},
                    {"name": "c.wav", "start": 0, "length": 1000,
                     "fade_enabled": true, "fade_in_samples": 64, "fade_out_samples": 64}
                ]},
                "midi": {"ins": 1, "outs": 1, "clips": []}
            }]
        });
        let actions = load_session_restore_actions_from_value(Path::new("/tmp"), &session)
            .expect("restore actions");
        assert_eq!(
            audio_clip_fades(&actions),
            vec![
                (true, DEFAULT_FADE_SAMPLES, 960),
                (false, 10, 0),
                (true, DEFAULT_FADE_SAMPLES, DEFAULT_FADE_SAMPLES),
            ]
        );
    }

    #[test]
    fn parse_audio_clip_data_clamps_enabled_fades_to_minimum() {
        let clip = serde_json::json!({
            "name": "g.wav",
            "start": 0,
            "length": 1000,
            "fade_enabled": true,
            "fade_in_samples": 10,
            "fade_out_samples": 10
        });
        let data = parse_audio_clip_data(&clip).expect("parse clip data");
        assert_eq!(data.fade_in_samples, DEFAULT_FADE_SAMPLES);
        assert_eq!(data.fade_out_samples, DEFAULT_FADE_SAMPLES);

        let clip = serde_json::json!({
            "name": "g.wav",
            "start": 0,
            "length": 1000,
            "fade_enabled": false,
            "fade_in_samples": 10,
            "fade_out_samples": 0
        });
        let data = parse_audio_clip_data(&clip).expect("parse clip data");
        assert_eq!(data.fade_in_samples, 10);
        assert_eq!(data.fade_out_samples, 0);
    }

    #[test]
    fn track_content_kind_restore_emits_action() {
        let session = serde_json::json!({
            "tracks": [{
                "name": "t1",
                "pitch_content_kind": "vocal",
                "audio": {"ins": 1, "outs": 1, "clips": []},
                "midi": {"ins": 0, "outs": 0, "clips": []}
            }]
        });
        let actions = load_session_restore_actions_from_value(Path::new("/tmp"), &session)
            .expect("restore actions");

        assert!(actions.iter().any(|action| matches!(
            action,
            Action::TrackSetContentKind { track_name, content_kind }
                if track_name == "t1"
                    && *content_kind == maolan_engine::message::PitchContentKind::Vocal
        )));
    }

    #[test]
    fn layered_clip_restore_preserves_layers_and_uses_grouped_add() {
        let layer_clip = serde_json::json!({
            "name": "choir.wav",
            "start": 0,
            "length": 48000,
            "layers": [{
                "id": "alto-harmony-1",
                "name": "Alto Harmony 1",
                "role": "Alto",
                "color": 8388608,
                "kind": "harmony",
                "source_layer_id": "alto",
                "muted": false,
                "solo": true,
                "clip": {"name": "alto-harmony.wav", "start": 0, "length": 48000}
            }]
        });
        let data = parse_audio_clip_data(&layer_clip).expect("parse layered clip");
        assert_eq!(data.layers.len(), 1);
        assert_eq!(data.layers[0].name, "Alto Harmony 1");
        assert_eq!(data.layers[0].clip.name, "alto-harmony.wav");
        assert_eq!(
            data.layers[0].kind,
            maolan_engine::message::AudioClipLayerKind::Harmony {
                source_layer_id: "alto".to_string(),
            }
        );

        let session = serde_json::json!({
            "tracks": [{
                "name": "t1",
                "audio": {"ins": 1, "outs": 1, "clips": [layer_clip]},
                "midi": {"ins": 1, "outs": 1, "clips": []}
            }]
        });
        let actions = load_session_restore_actions_from_value(Path::new("/tmp"), &session)
            .expect("restore layered clip");
        assert!(
            actions
                .iter()
                .any(|action| matches!(action, Action::AddGroupedClip { .. }))
        );
    }
}
