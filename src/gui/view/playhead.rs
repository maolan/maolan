use super::*;

impl Maolan {
    pub(super) fn playhead_bar_beat(
        &self,
        state: &crate::state::StateData,
        sample: usize,
    ) -> (u64, u64) {
        let mut bpm = self
            .transport
            .external_tempo_bpm
            .unwrap_or_else(|| {
                state
                    .tempo_points
                    .iter()
                    .rfind(|p| p.sample == 0)
                    .map(|p| p.bpm)
                    .unwrap_or(state.tempo)
            })
            .clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM);
        let (mut numerator, mut denominator) = state
            .time_signature_points
            .iter()
            .rfind(|p| p.sample == 0)
            .map(|p| (p.numerator.max(1), p.denominator.max(1)))
            .unwrap_or((
                state.time_signature_num.max(1),
                state.time_signature_denom.max(1),
            ));

        let mut tempo_idx = state.tempo_points.partition_point(|p| p.sample == 0);
        let mut tsig_idx = state
            .time_signature_points
            .partition_point(|p| p.sample == 0);

        let mut cursor = 0usize;
        let mut bar_number = 0u64;
        let mut bar_progress_quarters = 0.0_f64;

        while cursor < sample {
            let next_tempo = if self.transport.external_tempo_bpm.is_some() {
                usize::MAX
            } else {
                state
                    .tempo_points
                    .get(tempo_idx)
                    .map(|p| p.sample)
                    .unwrap_or(usize::MAX)
            };
            let next_tsig = state
                .time_signature_points
                .get(tsig_idx)
                .map(|p| p.sample)
                .unwrap_or(usize::MAX);
            let next_change = next_tempo.min(next_tsig).min(sample);
            let segment_len = next_change.saturating_sub(cursor);

            if segment_len > 0 {
                let samples_per_quarter = (self.transport.playback_rate_hz.max(1.0) * 60.0
                    / bpm.max(1.0) as f64)
                    .max(1.0);
                let segment_quarters = segment_len as f64 / samples_per_quarter;
                let quarters_per_bar =
                    (numerator.max(1) as f64 * (4.0 / denominator.max(1) as f64)).max(1.0e-9);
                let total_quarters = bar_progress_quarters + segment_quarters;
                let advanced_bars = (total_quarters / quarters_per_bar).floor() as u64;
                bar_number = bar_number.saturating_add(advanced_bars);
                bar_progress_quarters = total_quarters - advanced_bars as f64 * quarters_per_bar;
            }

            cursor = next_change;

            while let Some(point) = state.tempo_points.get(tempo_idx) {
                if point.sample != cursor {
                    break;
                }
                bpm = point.bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM);
                tempo_idx += 1;
            }
            while let Some(point) = state.time_signature_points.get(tsig_idx) {
                if point.sample != cursor {
                    break;
                }
                numerator = point.numerator.max(1);
                denominator = point.denominator.max(1);
                tsig_idx += 1;
            }
        }

        let beat_len_quarters = (4.0 / denominator.max(1) as f64).max(1.0e-9);
        let beat = ((bar_progress_quarters / beat_len_quarters).floor() as u64)
            .min(numerator.max(1) as u64 - 1)
            + 1;
        (bar_number, beat)
    }
}
