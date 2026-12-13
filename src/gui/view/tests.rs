use super::*;

#[test]
fn mtc_bar_conversion_uses_saved_tempo_only_until_clock_tempo_exists() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.tempo = 300.0;
        state.tempo_points = vec![crate::state::TempoPoint {
            sample: 0,
            bpm: 300.0,
        }];
    }

    {
        let state = app.state.read().expect("state lock poisoned");
        assert_eq!(app.playhead_bar_beat(&state, 96_000), (2, 3));
    }
    app.transport.external_tempo_bpm = Some(120.0);
    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(app.playhead_bar_beat(&state, 96_000), (1, 1));
}

#[test]
fn external_clock_tempo_drives_timeline_and_playhead_bars() {
    let mut app = Maolan::default();
    {
        let mut state = app.state.write().expect("state lock poisoned");
        state.tempo = 300.0;
        state.tempo_points = vec![crate::state::TempoPoint {
            sample: 0,
            bpm: 300.0,
        }];
    }
    app.transport.external_tempo_bpm = Some(120.0);
    app.transport.timeline_scale_bpm = Some(120.0);

    assert_eq!(app.transport.samples_per_bar(&app.state), 96_000.0);
    app.transport.external_tempo_bpm = Some(121.0);
    assert_eq!(app.transport.samples_per_bar(&app.state), 96_000.0);
    let state = app.state.read().expect("state lock poisoned");
    assert_eq!(app.playhead_bar_beat(&state, 288_000), (3, 1));
    assert_eq!(state.tempo_points[0].bpm, 300.0);
}
