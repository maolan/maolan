use super::*;
use crate::gui::*;

impl TransportUiState {
    pub(crate) fn is_running(&self) -> bool {
        self.playing && !self.paused
    }

    pub(crate) fn set_external_tempo_bpm(&mut self, bpm: f32) {
        self.set_external_tempo_bpm_at(bpm, Instant::now());
    }

    pub(crate) fn set_external_tempo_bpm_at(&mut self, bpm: f32, now: Instant) {
        self.external_tempo_bpm = Some(bpm);
        let scale_needs_update = self.timeline_scale_bpm.is_none_or(|scale| {
            let tolerance = (scale.abs() * 0.05).max(1.0);
            (scale - bpm).abs() > tolerance
        });
        if !scale_needs_update {
            self.timeline_scale_candidate = None;
            return;
        }
        match self.timeline_scale_candidate {
            Some((candidate, since))
                if candidate == bpm
                    && now.saturating_duration_since(since) >= Duration::from_millis(500) =>
            {
                self.timeline_scale_bpm = Some(bpm);
                self.timeline_scale_candidate = None;
            }
            Some((candidate, _)) if candidate == bpm => {}
            _ => self.timeline_scale_candidate = Some((bpm, now)),
        }
    }

    pub(crate) fn clear_external_tempo_bpm(&mut self) {
        self.external_tempo_bpm = None;
        self.timeline_scale_bpm = None;
        self.timeline_scale_candidate = None;
    }

    pub(crate) fn samples_per_beat(&self, state: &State) -> f32 {
        let state = state.read().expect("state lock poisoned");
        self.samples_per_beat_from(&state)
    }

    fn samples_per_beat_from(&self, state: &StateData) -> f32 {
        let tempo = self
            .timeline_scale_bpm
            .or(self.external_tempo_bpm)
            .unwrap_or(state.tempo)
            .max(1.0);
        let denom = state.time_signature_denom.max(1) as f32;
        let quarter = self.playback_rate_hz as f32 * 60.0 / tempo;
        quarter * (4.0 / denom)
    }

    pub(crate) fn samples_per_bar(&self, state: &State) -> f32 {
        let state = state.read().expect("state lock poisoned");
        self.samples_per_bar_from(&state)
    }

    fn samples_per_bar_from(&self, state: &StateData) -> f32 {
        let beats_per_bar = state.time_signature_num.max(1) as f32;
        self.samples_per_beat_from(state) * beats_per_bar
    }

    pub(crate) fn editor_timeline_samples(&self, state: &State, visible_samples: f32) -> f32 {
        let state = state.read().expect("state lock poisoned");
        let max_end_samples = state
            .tracks
            .iter()
            .filter(|track| track.name != METRONOME_TRACK_ID)
            .flat_map(|track| {
                let audio = track
                    .audio
                    .clips
                    .iter()
                    .map(|clip| clip.start.saturating_add(clip.length));
                let midi = track
                    .midi
                    .clips
                    .iter()
                    .map(|clip| clip.start.saturating_add(clip.length));
                audio.chain(midi)
            })
            .max()
            .unwrap_or(0) as f32;
        let right_padding_samples = visible_samples * 0.5;
        let min_timeline_samples = (self.samples_per_bar_from(&state)
            * crate::consts::workspace::MIN_TIMELINE_BARS)
            .max(1.0);
        max_end_samples
            .max(self.transport_samples.max(0.0) as f32 + right_padding_samples)
            .max(max_end_samples + right_padding_samples)
            .max(visible_samples)
            .max(min_timeline_samples)
    }

    pub(crate) fn start_meter_stop_decay(&mut self, state: &State) {
        if self.meter_stop_decay.is_some() {
            return;
        }
        let state = state.read().expect("state lock poisoned");
        let hw_out_db = state.hw_out_meter_db.clone();
        let track_meters = state
            .tracks
            .iter()
            .map(|track| (track.name.clone(), track.meter_out_db.clone()))
            .collect();
        drop(state);
        self.meter_stop_decay = Some(MeterStopDecay {
            started_at: Instant::now(),
            hw_out_db,
            track_meters,
        });
    }

    pub(crate) fn stop_meter_stop_decay(&mut self) {
        self.meter_stop_decay = None;
    }

    pub(crate) fn meter_stop_decay_snapshot(&mut self) -> Option<MeterSnapshotData> {
        let decay = self.meter_stop_decay.as_ref()?;
        let elapsed = decay.started_at.elapsed();
        let fraction = (elapsed.as_secs_f32() / Duration::from_secs(1).as_secs_f32()).min(1.0);
        let target = |db: f32| db + ((-90.0 - db) * fraction);
        let snapshot = (
            decay.hw_out_db.iter().copied().map(target).collect(),
            decay
                .track_meters
                .iter()
                .map(|(name, meters)| (name.clone(), meters.iter().copied().map(target).collect()))
                .collect(),
        );
        if fraction >= 1.0 {
            self.meter_stop_decay = None;
        }
        Some(snapshot)
    }

    pub(crate) fn record_automation_point(
        &mut self,
        state: &State,
        track_name: &str,
        target: TrackAutomationTarget,
        value: f32,
    ) {
        if !self.playing || self.paused {
            return;
        }
        let sample = self.transport_samples.max(0.0) as usize;
        let mut state = state.write().expect("state lock poisoned");
        let Some(track) = state.tracks.iter_mut().find(|t| t.name == track_name) else {
            return;
        };
        if track.automation_mode == crate::message::TrackAutomationMode::Read {
            return;
        }
        let previous_lane_height = track
            .lane_layout()
            .representative_height()
            .max(crate::consts::state_track::TRACK_SUBTRACK_MIN_HEIGHT);
        let previously_visible = track.automation_lane_count();
        if let Some(lane) = track
            .automation_lanes
            .iter_mut()
            .find(|lane| lane.target == target)
        {
            if let Some(existing) = lane.points.iter_mut().find(|p| p.sample == sample) {
                existing.value = value.clamp(0.0, 1.0);
            } else {
                lane.points.push(crate::state::TrackAutomationPoint {
                    sample,
                    value: value.clamp(0.0, 1.0),
                });
                lane.points.sort_unstable_by_key(|p| p.sample);
            }
            lane.visible = true;
        } else {
            track
                .automation_lanes
                .push(crate::state::TrackAutomationLane {
                    target,
                    visible: true,
                    points: vec![crate::state::TrackAutomationPoint {
                        sample,
                        value: value.clamp(0.0, 1.0),
                    }],
                });
        }
        let lanes_delta = track.automation_lane_count() as isize - previously_visible as isize;
        track.adjust_height_for_automation_lanes(previous_lane_height, lanes_delta);
    }
}

impl TimingState {
    pub(crate) fn snap_sample_to_bar(
        &self,
        sample: f32,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> usize {
        self.snap_mode
            .snap_sample(sample, samples_per_beat, samples_per_bar) as usize
    }

    pub(crate) fn snap_sample_to_bar_drag(
        &self,
        sample: f32,
        delta_samples: f32,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> usize {
        self.snap_mode
            .snap_sample_drag(sample, delta_samples, samples_per_beat, samples_per_bar)
            as usize
    }

    pub(crate) fn snap_interval_samples(
        &self,
        samples_per_beat: f32,
        samples_per_bar: f32,
    ) -> usize {
        self.snap_mode
            .interval_samples(samples_per_beat, samples_per_bar) as usize
    }
    pub(crate) fn sync_timing_inputs_from_selection(&mut self, state: &State) {
        let state = state.read().expect("state lock poisoned");
        if let Some(sample) = self.selected_tempo_points.iter().next().copied()
            && let Some(point) = state.tempo_points.iter().find(|p| p.sample == sample)
        {
            self.tempo_input = format!("{:.2}", point.bpm);
        }
        if let Some(sample) = self.selected_time_signature_points.iter().next().copied()
            && let Some(point) = state
                .time_signature_points
                .iter()
                .find(|p| p.sample == sample)
        {
            self.time_signature_num_input = point.numerator.to_string();
            self.time_signature_denom_input = point.denominator.to_string();
        }
    }
    pub(crate) fn selected_samples(&self) -> Vec<usize> {
        let mut samples = self
            .selected_tempo_points
            .iter()
            .chain(self.selected_time_signature_points.iter())
            .copied()
            .collect::<Vec<_>>();
        samples.sort_unstable();
        samples.dedup();
        samples
    }
    pub(crate) fn set_selection(
        &mut self,
        samples: impl IntoIterator<Item = usize>,
        lane: Option<TimingSelectionLane>,
    ) {
        let mut samples = samples.into_iter().collect::<Vec<_>>();
        samples.sort_unstable();
        samples.dedup();
        self.selected_tempo_points.clear();
        self.selected_tempo_points.extend(samples.iter().copied());
        self.selected_time_signature_points.clear();
        self.selected_time_signature_points
            .extend(samples.iter().copied());
        self.timing_selection_lane = if samples.is_empty() { None } else { lane };
    }
    pub(crate) fn clip_edge_snap_enabled(&self) -> bool {
        matches!(self.snap_mode, crate::message::SnapMode::Clips)
    }
}

impl PendingOpsState {
    pub(crate) fn save_ready(&self) -> bool {
        self.pending_save_tracks.is_empty()
            && self.pending_save_clap_tracks.is_empty()
            && self.pending_save_clap_clips.is_empty()
            && self.vst3_save_ready()
    }

    fn vst3_save_ready(&self) -> bool {
        !crate::platform_caps::REQUIRE_VST3_STATE_FOR_SAVE
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn schedule_audio_peak_rebuild(
        &mut self,
        track_name: &str,
        clip_name: &str,
        start: usize,
        length: usize,
        offset: usize,
        source_path: std::path::PathBuf,
    ) -> Option<Task<Message>> {
        let key = Maolan::audio_clip_key(track_name, clip_name, start, length, offset);
        if !self.pending_peak_rebuilds.insert(key) {
            return None;
        }

        let track_name = track_name.to_string();
        let clip_name = clip_name.to_string();
        std::thread::spawn(move || {
            if Maolan::stream_audio_clip_peaks_to_queue(
                &source_path,
                track_name.clone(),
                clip_name.clone(),
                start,
                length,
                offset,
            )
            .is_err()
                && let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock()
            {
                queue.push(crate::gui::AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: 0,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
        });
        Some(Task::none())
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn schedule_audio_peak_file_load(
        &mut self,
        track_name: &str,
        clip_name: &str,
        start: usize,
        length: usize,
        offset: usize,
        peaks_path: std::path::PathBuf,
    ) -> Option<Task<Message>> {
        let key = Maolan::audio_clip_key(track_name, clip_name, start, length, offset);
        if !self.pending_peak_rebuilds.insert(key) {
            return None;
        }
        let track_name = track_name.to_string();
        let clip_name = clip_name.to_string();
        std::thread::spawn(move || {
            if Maolan::stream_peak_file_to_queue(
                &peaks_path,
                track_name.clone(),
                clip_name.clone(),
                start,
                length,
                offset,
            )
            .is_err()
                && let Ok(mut queue) = AUDIO_PEAK_UPDATES.lock()
            {
                queue.push(crate::gui::AudioPeakChunkUpdate {
                    track_name,
                    clip_name,
                    start,
                    length,
                    offset,
                    channels: 0,
                    target_bins: 0,
                    bin_start: 0,
                    peaks: Vec::new(),
                    done: true,
                });
            }
        });
        Some(Task::none())
    }
}
