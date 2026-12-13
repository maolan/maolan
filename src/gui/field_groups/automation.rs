use super::*;
use crate::gui::update::AutomationTrackView;
use crate::gui::*;
use crate::message::TrackAutomationMode;

impl AutomationRuntimeState {
    pub(crate) fn end_touch_gesture(&mut self, track_name: &str, key: AutomationWriteKey) {
        if let Some(active) = self.touch_active_keys.get_mut(track_name) {
            active.remove(&key);
            if active.is_empty() {
                self.touch_active_keys.remove(track_name);
            }
        }
        if let Some(values) = self.touch_automation_overrides.get_mut(track_name) {
            values.remove(&key);
            if values.is_empty() {
                self.touch_automation_overrides.remove(track_name);
            }
        }
    }

    pub(crate) fn collect_track_automation_actions(
        &mut self,
        sample: usize,
        tracks: &[AutomationTrackView<'_>],
    ) -> Vec<Action> {
        let now = Instant::now();
        for (track_name, active_keys) in self.touch_active_keys.iter_mut() {
            let values = self.touch_automation_overrides.get(track_name);
            active_keys.retain(|key| {
                if Maolan::key_has_explicit_gesture_lifecycle(*key) {
                    true
                } else {
                    values.and_then(|map| map.get(key)).is_some_and(|entry| {
                        now.duration_since(entry.updated_at) <= Duration::from_millis(220)
                    })
                }
            });
        }
        self.touch_active_keys.retain(|_, keys| !keys.is_empty());
        for (track_name, values) in self.touch_automation_overrides.iter_mut() {
            let active = self.touch_active_keys.get(track_name);
            values.retain(|key, entry| {
                active.is_some_and(|set| set.contains(key))
                    || now.duration_since(entry.updated_at) <= Duration::from_millis(220)
            });
        }
        self.touch_automation_overrides
            .retain(|_, values| !values.is_empty());

        let mut actions = Vec::new();
        for track in tracks {
            if track.automation_mode == TrackAutomationMode::Write {
                continue;
            }
            let mut vol = None;
            let mut bal = None;
            let mut midi_cc_updates: Vec<(u8, u8, u8)> = Vec::new();
            let runtime = match self.track_automation_runtime.get_mut(track.name) {
                Some(runtime) => runtime,
                None => self
                    .track_automation_runtime
                    .entry(track.name.to_string())
                    .or_default(),
            };
            for lane in track.automation_lanes {
                let Some(key) = Maolan::automation_key(&lane.target) else {
                    continue;
                };
                let override_value = match track.automation_mode {
                    TrackAutomationMode::Touch => self
                        .touch_automation_overrides
                        .get(track.name)
                        .and_then(|values| values.get(&key))
                        .and_then(|entry| {
                            let active = self
                                .touch_active_keys
                                .get(track.name)
                                .is_some_and(|set| set.contains(&key));
                            let fresh =
                                now.duration_since(entry.updated_at) <= Duration::from_millis(220);
                            (active || fresh).then_some(entry.value)
                        }),
                    TrackAutomationMode::Latch => self
                        .latch_automation_overrides
                        .get(track.name)
                        .and_then(|values| values.get(&key))
                        .copied(),
                    _ => None,
                };
                let value = override_value
                    .or_else(|| Maolan::automation_lane_value_at(&lane.points, sample));
                match &lane.target {
                    TrackAutomationTarget::Volume => vol = value,
                    TrackAutomationTarget::Balance => bal = value,
                    TrackAutomationTarget::MidiCc { channel, cc } => {
                        if let Some(v) = value {
                            let cc_value = (v * 127.0).round() as u8;
                            midi_cc_updates.push((*channel, *cc, cc_value));
                        }
                    }
                    #[cfg(unix)]
                    TrackAutomationTarget::Lv2Parameter {
                        instance_id,
                        index,
                        min,
                        max,
                    } => {
                        if track.frozen {
                            continue;
                        }
                        #[cfg(unix)]
                        if let Some(v) = value {
                            let lo = min.min(*max);
                            let hi = max.max(*min);
                            let param_value = (lo + v * (hi - lo)).clamp(lo, hi);
                            let key = (*instance_id, *index);
                            if runtime
                                .lv2_params
                                .get(&key)
                                .is_none_or(|current| (current - param_value).abs() >= 0.0005)
                            {
                                runtime.lv2_params.insert(key, param_value);
                                actions.push(Action::TrackSetLv2ControlValue {
                                    track_name: track.name.to_string(),
                                    instance_id: *instance_id,
                                    index: *index,
                                    value: param_value,
                                });
                            }
                        }
                    }
                    #[cfg(not(unix))]
                    TrackAutomationTarget::Lv2Parameter { .. } => {}
                    TrackAutomationTarget::Vst3Parameter {
                        instance_id,
                        param_id,
                    } => {
                        if track.frozen {
                            continue;
                        }
                        if let Some(v) = value {
                            let param_value = v.clamp(0.0, 1.0);
                            let key = (*instance_id, *param_id);
                            if runtime
                                .vst3_params
                                .get(&key)
                                .is_none_or(|current| (current - param_value).abs() >= 0.0005)
                            {
                                runtime.vst3_params.insert(key, param_value);
                                actions.push(Action::TrackSetVst3Parameter {
                                    track_name: track.name.to_string(),
                                    instance_id: *instance_id,
                                    param_id: *param_id,
                                    value: param_value,
                                });
                            }
                        }
                    }
                    #[cfg(target_os = "macos")]
                    TrackAutomationTarget::AuParameter {
                        instance_id,
                        param_index,
                    } => {
                        if track.frozen {
                            continue;
                        }
                        if let Some(v) = value {
                            let param_value = v.clamp(0.0, 1.0);
                            let key = (*instance_id, *param_index);
                            if runtime
                                .au_params
                                .get(&key)
                                .is_none_or(|current| (current - param_value).abs() >= 0.0005)
                            {
                                runtime.au_params.insert(key, param_value);
                                actions.push(Action::TrackSetAuParameter {
                                    track_name: track.name.to_string(),
                                    instance_id: *instance_id,
                                    param_index: *param_index,
                                    value: param_value,
                                });
                            }
                        }
                    }
                    TrackAutomationTarget::ClapParameter {
                        instance_id,
                        param_id,
                        min,
                        max,
                    } => {
                        if track.frozen {
                            continue;
                        }
                        if let Some(v) = value {
                            let lo = min.min(*max);
                            let hi = max.max(*min);
                            let param_value = (lo + v as f64 * (hi - lo)).clamp(lo, hi);
                            let key = (*instance_id, *param_id);
                            if runtime
                                .clap_params
                                .get(&key)
                                .is_none_or(|current| (current - param_value).abs() >= 0.0005)
                            {
                                runtime.clap_params.insert(key, param_value);
                                actions.push(Action::TrackSetClapParameterAt {
                                    track_name: track.name.to_string(),
                                    instance_id: *instance_id,
                                    param_id: *param_id,
                                    value: param_value,
                                    frame: 0,
                                });
                            }
                        }
                    }
                    TrackAutomationTarget::MixOsc { .. } => {}
                }
            }

            if let Some(v) = vol {
                let level_db = (-90.0 + v * 110.0).clamp(-90.0, 20.0);
                if runtime
                    .level_db
                    .is_none_or(|current| (current - level_db).abs() >= 0.1)
                {
                    runtime.level_db = Some(level_db);
                    actions.push(Action::TrackAutomationLevel(
                        track.name.to_string(),
                        level_db,
                    ));
                }
            }
            if let Some(v) = bal {
                let balance = (v * 2.0 - 1.0).clamp(-1.0, 1.0);
                if runtime
                    .balance
                    .is_none_or(|current| (current - balance).abs() >= 0.01)
                {
                    runtime.balance = Some(balance);
                    actions.push(Action::TrackAutomationBalance(
                        track.name.to_string(),
                        balance,
                    ));
                }
            }
            for (channel, cc, value) in midi_cc_updates {
                let key = (channel, cc);
                if runtime
                    .midi_cc
                    .get(&key)
                    .is_none_or(|current| *current != value)
                {
                    runtime.midi_cc.insert(key, value);
                    actions.push(Action::TrackMidiCc {
                        track_name: track.name.to_string(),
                        channel,
                        cc,
                        value,
                    });
                }
            }
        }
        actions
    }
}
