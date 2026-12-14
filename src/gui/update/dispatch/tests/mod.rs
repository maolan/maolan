    use super::*;
    use maolan_widgets::iced::Point;
    use serde_json::json;

    fn audio_track(name: &str, clip_starts: &[usize]) -> crate::state::Track {
        let mut track = crate::state::Track::new(name.to_string(), 0.0, 2, 2, 0, 0);
        for &start in clip_starts {
            track.audio.clips.push(crate::state::AudioClip {
                name: format!("{name}.wav"),
                start,
                length: 100,
                offset: 0,
                ..Default::default()
            });
        }
        track
    }

    fn select(state: &mut crate::state::StateData, track: &str, clip: usize, kind: Kind) {
        state.selected_clips.insert(crate::state::ClipId {
            track_idx: track.to_string(),
            clip_idx: clip,
            kind,
        });
    }

    fn move_target(m: &Action) -> (&str, &str, usize) {
        let Action::ClipMove { from, to, .. } = m else {
            panic!("expected ClipMove");
        };
        (&from.track_name, &to.track_name, to.sample_offset)
    }


mod basic;
mod piano;
