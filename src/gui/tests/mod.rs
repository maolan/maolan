use super::settings::scan_track_templates;
use super::*;
#[cfg(unix)]
use maolan_engine::message::PluginGraphNode;
#[cfg(unix)]
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) static AUDIO_PEAK_TEST_GUARD: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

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

mod editing;
mod media;
mod misc;
mod plugin;
mod session;
mod transport;
