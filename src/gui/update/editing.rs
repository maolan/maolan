use super::*;

impl Maolan {
    pub(in crate::gui) fn folder_children_for(&self, folder_name: &str) -> Vec<String> {
        let state = self.state.read().expect("state lock poisoned");
        let mut children = Vec::new();
        let mut to_process = vec![folder_name.to_string()];
        while let Some(parent) = to_process.pop() {
            for track in &state.tracks {
                if track.parent_track.as_deref() == Some(&parent) {
                    children.push(track.name.clone());
                    if track.is_folder {
                        to_process.push(track.name.clone());
                    }
                }
            }
        }
        children
    }

    pub(in crate::gui) fn expand_request_to_folder_children(
        &self,
        action: &Action,
    ) -> Option<Vec<Action>> {
        let (source_track, builder): (&str, fn(String, &Action) -> Action) = match action {
            Action::TrackToggleSolo(track_name) => {
                (track_name.as_str(), |name, _| Action::TrackToggleSolo(name))
            }
            _ => return None,
        };
        let state = self.state.read().expect("state lock poisoned");
        let is_folder = state
            .tracks
            .iter()
            .any(|t| t.name == source_track && t.is_folder);
        drop(state);
        if !is_folder {
            return None;
        }
        let children = self.folder_children_for(source_track);
        if children.is_empty() {
            return None;
        }
        let mut expanded = vec![builder(source_track.to_string(), action)];
        expanded.extend(children.into_iter().map(|name| builder(name, action)));
        Some(expanded)
    }

    pub(crate) fn automation_lane_value_at(
        points: &[TrackAutomationPoint],
        sample: usize,
    ) -> Option<f32> {
        if points.is_empty() {
            return None;
        }
        let mut sorted: Vec<&TrackAutomationPoint> = points.iter().collect();
        sorted.sort_unstable_by_key(|p| p.sample);
        if sample <= sorted[0].sample {
            return Some(sorted[0].value.clamp(0.0, 1.0));
        }
        if sample >= sorted[sorted.len().saturating_sub(1)].sample {
            return Some(sorted[sorted.len().saturating_sub(1)].value.clamp(0.0, 1.0));
        }
        for segment in sorted.windows(2) {
            let left = segment[0];
            let right = segment[1];
            if sample < left.sample || sample > right.sample {
                continue;
            }
            let span = right.sample.saturating_sub(left.sample).max(1) as f32;
            let t = (sample.saturating_sub(left.sample) as f32 / span).clamp(0.0, 1.0);
            let value = left.value + (right.value - left.value) * t;
            return Some(value.clamp(0.0, 1.0));
        }
        None
    }

    pub(in crate::gui) fn format_sysex_hex(data: &[u8]) -> String {
        data.iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(in crate::gui) fn parse_sysex_hex(raw: &str) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        for token in raw
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
        {
            let normalized = token
                .strip_prefix("0x")
                .or_else(|| token.strip_prefix("0X"))
                .unwrap_or(token);
            let byte = u8::from_str_radix(normalized, 16)
                .map_err(|_| format!("Invalid hex byte '{token}'"))?;
            out.push(byte);
        }
        if out.is_empty() {
            return Err("SysEx payload is empty".to_string());
        }
        if !matches!(out.first(), Some(0xF0) | Some(0xF7)) {
            out.insert(0, 0xF0);
        }
        if out.first() == Some(&0xF0) && out.last() != Some(&0xF7) {
            out.push(0xF7);
        }
        Ok(out)
    }

    pub(in crate::gui) fn sysex_to_engine(
        points: &[PianoSysExPoint],
    ) -> Vec<maolan_engine::message::MidiRawEventData> {
        points
            .iter()
            .map(|p| maolan_engine::message::MidiRawEventData {
                sample: p.sample,
                data: p.data.clone(),
            })
            .collect()
    }

    pub(in crate::gui) fn sync_editor_scrollbars(&self) -> Task<Message> {
        let y = self.ui.editor_scroll_y.clamp(0.0, 1.0);
        // One absolute content offset for every synced horizontal
        // scrollable; each clamps it to its own viewport, so differing
        // viewport widths (e.g. the editor's scrollbar gutter) can no
        // longer drift the ruler/tempo out of alignment.
        let offset_px = crate::workspace::timeline_scroll_offset_px(
            self.ui.editor_scroll_origin_samples,
            self.pixels_per_sample(),
        );
        Task::batch(vec![
            operation::snap_to(
                Id::new(EDITOR_SCROLL_ID),
                operation::RelativeOffset {
                    x: None,
                    y: Some(y),
                },
            ),
            operation::scroll_to(
                Id::new(EDITOR_TIMELINE_SCROLL_ID),
                operation::AbsoluteOffset {
                    x: Some(offset_px),
                    y: None,
                },
            ),
            operation::scroll_to(
                Id::new(WORKSPACE_TEMPO_SCROLL_ID),
                operation::AbsoluteOffset {
                    x: Some(offset_px),
                    y: None,
                },
            ),
            operation::scroll_to(
                Id::new(WORKSPACE_RULER_SCROLL_ID),
                operation::AbsoluteOffset {
                    x: Some(offset_px),
                    y: None,
                },
            ),
            operation::snap_to(
                Id::new(TRACKS_SCROLL_ID),
                operation::RelativeOffset {
                    x: None,
                    y: Some(y),
                },
            ),
        ])
    }

    pub(in crate::gui) fn sync_piano_scrollbars(&self) -> Task<Message> {
        let (x, y) = {
            let state = self.state.read().expect("state lock poisoned");
            (
                state.piano_scroll_x.clamp(0.0, 1.0),
                state.piano_scroll_y.clamp(0.0, 1.0),
            )
        };
        Task::batch(vec![
            operation::snap_to(
                Id::new(NOTES_SCROLL_ID),
                operation::RelativeOffset {
                    x: Some(x),
                    y: Some(y),
                },
            ),
            operation::snap_to(
                Id::new(KEYS_SCROLL_ID),
                operation::RelativeOffset {
                    x: None,
                    y: Some(y),
                },
            ),
            operation::snap_to(
                Id::new(CTRL_SCROLL_ID),
                operation::RelativeOffset {
                    x: Some(x),
                    y: None,
                },
            ),
            operation::snap_to(
                Id::new(PIANO_TEMPO_SCROLL_ID),
                operation::RelativeOffset {
                    x: Some(x),
                    y: None,
                },
            ),
            operation::snap_to(
                Id::new(PIANO_RULER_SCROLL_ID),
                operation::RelativeOffset {
                    x: Some(x),
                    y: None,
                },
            ),
        ])
    }

    pub(in crate::gui) fn normalize_period_frames(period_frames: usize) -> usize {
        let v = period_frames.clamp(1, 65536);
        if v.is_power_of_two() {
            v
        } else {
            v.next_power_of_two().min(65536)
        }
    }

    pub(in crate::gui) fn smooth_meter_db_levels(current: &mut Vec<f32>, target: &[f32]) {
        const RELEASE_DB_PER_UPDATE: f32 = 12.0;

        if current.len() != target.len() {
            *current = target
                .iter()
                .copied()
                .map(Self::quantize_meter_db)
                .collect();
            return;
        }

        for (cur, tgt) in current.iter_mut().zip(target.iter().copied()) {
            let next = if tgt > *cur {
                *cur + (tgt - *cur) * ATTACK_ALPHA
            } else {
                (*cur - RELEASE_DB_PER_UPDATE).max(tgt)
            };
            *cur = next.clamp(-90.0, 20.0);
        }
    }

    pub(in crate::gui) fn midi_lane_at_position(&self, position: Point) -> Option<(String, usize)> {
        let state = self.state.read().expect("state lock poisoned");
        for (track, y_offset) in crate::workspace::editor_track_rows(&state.tracks) {
            let track_top = y_offset;
            let height = if track.is_folder {
                track.folder_content_height()
            } else {
                track.height
            };
            let track_bottom = y_offset + height;
            if position.y < track_top || position.y >= track_bottom {
                continue;
            }
            if track.midi_lane_count() == 0 {
                return None;
            }
            let local_y = (position.y - y_offset).max(0.0);
            let layout = track.lane_layout();
            let midi_top = track.lane_top(Kind::MIDI, 0);
            let last_midi = track.midi.ins.saturating_sub(1);
            let midi_bottom = track.lane_top(Kind::MIDI, last_midi)
                + layout.lane_height_for(Kind::MIDI, last_midi);
            if local_y < midi_top || local_y > midi_bottom {
                return None;
            }
            let lane = track
                .lane_index_at_y(Kind::MIDI, local_y)
                .min(track.midi.ins.saturating_sub(1));
            return Some((track.name.clone(), lane));
        }
        None
    }

    pub(in crate::gui) fn clip_at_position(
        &self,
        position: Point,
    ) -> Option<(String, Kind, usize)> {
        let pps = self.pixels_per_sample().max(1.0e-6);
        let state = self.state.read().expect("state lock poisoned");
        for (track, y_offset) in crate::workspace::editor_track_rows(&state.tracks) {
            let height = if track.is_folder {
                track.folder_content_height()
            } else {
                track.height
            };
            if position.y < y_offset || position.y >= y_offset + height {
                continue;
            }
            let local_y = (position.y - y_offset).max(0.0);
            let local_x = position.x.max(0.0);
            let layout = track.lane_layout();
            let audio_clip_h = layout.lane_height_for(Kind::Audio, 0).max(12.0);

            if track.audio.ins > 0 {
                let audio_top = track.lane_top(Kind::Audio, 0);
                let audio_bottom = audio_top + audio_clip_h;
                if local_y >= audio_top && local_y <= audio_bottom {
                    // The widget stack draws later clips on top and iced
                    // routes presses to the topmost widget under the cursor,
                    // so hover must resolve to that same clip — otherwise
                    // the cursor can promise a resize the press won't
                    // deliver. Bounds are half-open to match
                    // `Rectangle::contains`.
                    return track
                        .audio
                        .clips
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, clip)| {
                            let cx = clip.start as f32 * pps;
                            let cw = (clip.length as f32 * pps).max(MIN_CLIP_WIDTH_PX);
                            local_x >= cx && local_x < cx + cw
                        })
                        .map(|(idx, _)| (track.name.clone(), Kind::Audio, idx));
                }
            }

            if track.midi.ins > 0 {
                let midi_lane = track
                    .lane_index_at_y(Kind::MIDI, local_y)
                    .min(track.midi.ins.saturating_sub(1));
                let midi_top = track.lane_top(Kind::MIDI, midi_lane);
                let midi_clip_h = layout.lane_height_for(Kind::MIDI, midi_lane).max(12.0);
                let midi_bottom = midi_top + midi_clip_h;
                if local_y >= midi_top && local_y <= midi_bottom {
                    // Same topmost-wins rule as the audio branch: iced routes
                    // the press to the visually topmost widget, so hover must
                    // agree. Bounds are half-open to match
                    // `Rectangle::contains`.
                    return track
                        .midi
                        .clips
                        .iter()
                        .enumerate()
                        .rev()
                        .find(|(_, clip)| {
                            let lane = clip.input_channel.min(track.midi.ins.saturating_sub(1));
                            if lane != midi_lane {
                                return false;
                            }
                            let cx = clip.start as f32 * pps;
                            let cw = (clip.length as f32 * pps).max(MIN_CLIP_WIDTH_PX);
                            local_x >= cx && local_x < cx + cw
                        })
                        .map(|(idx, _)| (track.name.clone(), Kind::MIDI, idx));
                }
            }

            return None;
        }
        None
    }

    pub(in crate::gui) fn clip_resize_handle_at_position(
        &self,
        position: Point,
    ) -> Option<(String, usize, Kind, bool)> {
        // Use the same width and clamp as the clip widget's edge mouse areas.
        let handle_width = maolan_widgets::clip::CLIP_RESIZE_HANDLE_WIDTH;

        let (track_name, kind, clip_index) = self.clip_at_position(position)?;
        let pps = self.pixels_per_sample().max(1.0e-6);
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|track| track.name == track_name)?;
        let (start, length, locked) = match kind {
            Kind::Audio => {
                let clip = track.audio.clips.get(clip_index)?;
                (clip.start, clip.length, clip.take_lane_locked)
            }
            Kind::MIDI => {
                let clip = track.midi.clips.get(clip_index)?;
                (clip.start, clip.length, clip.take_lane_locked)
            }
        };
        if locked {
            return None;
        }

        let left = start as f32 * pps;
        let width = (length as f32 * pps).max(MIN_CLIP_WIDTH_PX);
        let right = left + width;
        let threshold = handle_width.min(width / 2.0);
        // Half-open intervals `[left, left + threshold)` and
        // `[right - threshold, right)` — exactly the clip widget's edge
        // mouse areas (`Rectangle::contains` excludes the right edge), so the
        // cursor never promises a resize the press won't capture.
        let is_right_side = if position.x >= left && position.x < left + threshold {
            false
        } else if position.x >= right - threshold && position.x < right {
            true
        } else {
            return None;
        };

        Some((track_name, clip_index, kind, is_right_side))
    }

    pub(in crate::gui) fn update_cut_indicator(&mut self, position: Point) {
        let mut y_offset = 0.0f32;
        let mut indicator = None;
        {
            let state = self.state.read().expect("state lock poisoned");
            for track in state.tracks.iter().filter(|t| t.name != METRONOME_TRACK_ID) {
                let track_top = y_offset;
                let track_bottom = y_offset + track.height;
                if position.y < track_top || position.y > track_bottom {
                    y_offset += track.height;
                    continue;
                }
                indicator = Some((position.x, y_offset, track.height));
                break;
            }
        }
        let mut state = self.state.write().expect("state lock poisoned");
        state.cut_indicator = indicator;
    }

    pub(in crate::gui) fn selected_group_candidate(&self) -> Option<(String, Kind, Vec<usize>)> {
        let state = self.state.read().expect("state lock poisoned");
        let mut selected: Vec<_> = state.selected_clips.iter().cloned().collect();
        if selected.len() < 2 {
            return None;
        }
        selected.sort_by_key(|clip| clip.clip_idx);
        let first = selected.first()?.clone();
        if selected
            .iter()
            .any(|clip| clip.track_idx != first.track_idx || clip.kind != first.kind)
        {
            return None;
        }
        let track = state
            .tracks
            .iter()
            .find(|track| track.name == first.track_idx)?;
        let valid = match first.kind {
            Kind::Audio => selected.iter().all(|clip| {
                track
                    .audio
                    .clips
                    .get(clip.clip_idx)
                    .is_some_and(|clip| !clip.is_group())
            }),
            Kind::MIDI => selected.iter().all(|clip| {
                track
                    .midi
                    .clips
                    .get(clip.clip_idx)
                    .is_some_and(|clip| !clip.is_group())
            }),
        };
        if !valid {
            return None;
        }
        Some((
            first.track_idx,
            first.kind,
            selected.into_iter().map(|clip| clip.clip_idx).collect(),
        ))
    }

    pub(in crate::gui) fn reverse_clips_from_context_menu(
        &mut self,
        track_idx: String,
        clip_idx: usize,
        kind: Kind,
    ) -> Task<Message> {
        let clicked = crate::state::ClipId {
            track_idx,
            clip_idx,
            kind,
        };
        let targets = {
            let state = self.state.read().expect("state lock poisoned");
            let mut targets: Vec<_> = if state.selected_clips.contains(&clicked) {
                state.selected_clips.iter().cloned().collect()
            } else {
                vec![clicked]
            };
            targets.sort_by(|a, b| {
                a.track_idx
                    .cmp(&b.track_idx)
                    .then_with(|| (a.kind as u8).cmp(&(b.kind as u8)))
                    .then_with(|| a.clip_idx.cmp(&b.clip_idx))
            });
            targets
        };
        if targets.is_empty() {
            return Task::none();
        }

        let mut actions = Vec::new();
        {
            let state = self.state.read().expect("state lock poisoned");
            for target in targets {
                let Some(track) = state
                    .tracks
                    .iter()
                    .find(|track| track.name == target.track_idx)
                else {
                    continue;
                };
                let reversed = match target.kind {
                    Kind::Audio => track
                        .audio
                        .clips
                        .get(target.clip_idx)
                        .map(|clip| !clip.reversed),
                    Kind::MIDI => track
                        .midi
                        .clips
                        .get(target.clip_idx)
                        .map(|clip| !clip.reversed),
                };
                let Some(reversed) = reversed else {
                    continue;
                };
                actions.push(Action::SetClipReversed {
                    track_name: target.track_idx,
                    clip_index: target.clip_idx,
                    kind: target.kind,
                    reversed,
                });
            }
        }

        match actions.len() {
            0 => Task::none(),
            1 => self.send(actions.remove(0)),
            _ => {
                let mut tasks = Vec::with_capacity(actions.len() + 2);
                tasks.push(self.send(Action::BeginHistoryGroup));
                tasks.extend(actions.into_iter().map(|action| self.send(action)));
                tasks.push(self.send(Action::EndHistoryGroup));
                Task::batch(tasks)
            }
        }
    }

    pub(in crate::gui) fn group_selected_clips(&mut self) -> Task<Message> {
        let Some((track_name, kind, mut clip_indices)) = self.selected_group_candidate() else {
            self.state.write().expect("state lock poisoned").message =
                "Select two or more clips of the same type on one track to group".to_string();
            return Task::none();
        };
        clip_indices.sort_unstable();
        let grouped_count = clip_indices.len();
        let mut tasks = vec![self.send(Action::BeginHistoryGroup)];
        match kind {
            Kind::Audio => {
                let Some(track) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|track| track.name == track_name)
                    .cloned()
                else {
                    return Task::none();
                };
                let mut clips: Vec<_> = clip_indices
                    .iter()
                    .filter_map(|idx| track.audio.clips.get(*idx).cloned())
                    .collect();
                if clips.len() < 2 {
                    return Task::none();
                }
                clips.sort_by_key(|clip| clip.start);
                let group_start = clips.iter().map(|clip| clip.start).min().unwrap_or(0);
                let group_end = clips
                    .iter()
                    .map(|clip| clip.start.saturating_add(clip.length))
                    .max()
                    .unwrap_or(group_start);
                let mut grouped_clips = clips;
                for child in &mut grouped_clips {
                    child.start = child.start.saturating_sub(group_start);
                    child.normalize_group_children();
                }
                tasks.push(self.send(Action::RemoveClip {
                    track_name: track_name.clone(),
                    kind,
                    clip_indices: clip_indices.clone(),
                }));
                tasks.push(
                    self.send(Action::AddGroupedClip {
                        track_name: track_name.clone(),
                        kind,
                        audio_clip: Some(Box::new(Self::audio_clip_to_data(
                            &crate::state::AudioClip {
                                id: crate::state::generate_clip_id(),
                                name: "Group".to_string(),
                                start: group_start,
                                length: group_end.saturating_sub(group_start).max(1),
                                offset: 0,
                                input_channel: grouped_clips
                                    .first()
                                    .map(|clip| clip.input_channel)
                                    .unwrap_or(0),
                                muted: grouped_clips.iter().all(|clip| clip.muted),
                                reversed: false,
                                groove: None,
                                gain_db: 0.0,
                                edit_actions: Vec::new(),
                                max_length_samples: group_end.saturating_sub(group_start).max(1),
                                source_length_samples: 0,
                                peaks_file: None,
                                peaks: Default::default(),
                                fade_enabled: true,
                                fade_in_samples: DEFAULT_FADE_SAMPLES,
                                fade_out_samples: DEFAULT_FADE_SAMPLES,
                                pitch_correction_preview_name: None,
                                pitch_correction_source_name: None,
                                pitch_correction_source_offset: None,
                                pitch_correction_source_length: None,
                                pitch_correction_points: vec![],
                                pitch_correction_frame_likeness: None,
                                pitch_correction_inertia_ms: None,
                                pitch_correction_formant_compensation: None,
                                pitch_correction_detector: Default::default(),
                                pitch_correction_mode: Default::default(),
                                take_lane_override: None,
                                take_lane_pinned: false,
                                take_lane_locked: false,
                                plugin_graph_json: None,
                                grouped_clips,
                                layers: vec![],
                                content_kind: Default::default(),
                                layer_manifest: None,
                            },
                        ))),
                        midi_clip: None,
                    }),
                );
            }
            Kind::MIDI => {
                let Some(track) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|track| track.name == track_name)
                    .cloned()
                else {
                    return Task::none();
                };
                let mut clips: Vec<_> = clip_indices
                    .iter()
                    .filter_map(|idx| track.midi.clips.get(*idx).cloned())
                    .collect();
                if clips.len() < 2 {
                    return Task::none();
                }
                clips.sort_by_key(|clip| clip.start);
                let group_start = clips.iter().map(|clip| clip.start).min().unwrap_or(0);
                let group_end = clips
                    .iter()
                    .map(|clip| clip.start.saturating_add(clip.length))
                    .max()
                    .unwrap_or(group_start);
                let mut grouped_clips = clips;
                for child in &mut grouped_clips {
                    child.start = child.start.saturating_sub(group_start);
                    child.normalize_group_children();
                }
                tasks.push(self.send(Action::RemoveClip {
                    track_name: track_name.clone(),
                    kind,
                    clip_indices: clip_indices.clone(),
                }));
                tasks.push(
                    self.send(Action::AddGroupedClip {
                        track_name: track_name.clone(),
                        kind,
                        audio_clip: None,
                        midi_clip: Some(Self::midi_clip_to_data(&crate::state::MIDIClip {
                            id: crate::state::generate_clip_id(),
                            name: "Group".to_string(),
                            start: group_start,
                            length: group_end.saturating_sub(group_start).max(1),
                            offset: 0,
                            input_channel: grouped_clips
                                .first()
                                .map(|clip| clip.input_channel)
                                .unwrap_or(0),
                            muted: grouped_clips.iter().all(|clip| clip.muted),
                            reversed: false,
                            groove: None,
                            max_length_samples: group_end.saturating_sub(group_start).max(1),
                            take_lane_override: None,
                            take_lane_pinned: false,
                            take_lane_locked: false,
                            grouped_clips,
                        })),
                    }),
                );
            }
        }
        tasks.push(self.send(Action::EndHistoryGroup));
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.selected_clips.clear();
            state.clip_context_menu = None;
            state.message = format!("Grouped {} clips", grouped_count);
        }
        Task::batch(tasks)
    }

    pub(in crate::gui) fn ungroup_clip(
        &mut self,
        track_name: String,
        clip_idx: usize,
        kind: Kind,
    ) -> Task<Message> {
        let mut tasks = vec![self.send(Action::BeginHistoryGroup)];
        match kind {
            Kind::Audio => {
                let Some(group) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|track| track.name == track_name)
                    .and_then(|track| track.audio.clips.get(clip_idx))
                    .cloned()
                else {
                    return Task::none();
                };
                if !group.is_group() {
                    return Task::none();
                }
                tasks.push(self.send(Action::RemoveClip {
                    track_name: track_name.clone(),
                    kind,
                    clip_indices: vec![clip_idx],
                }));
                for mut child in group.grouped_clips {
                    child.start = child.start.saturating_add(group.start);
                    if child.is_group() {
                        tasks.push(self.send(Action::AddGroupedClip {
                            track_name: track_name.clone(),
                            kind,
                            audio_clip: Some(Box::new(Self::audio_clip_to_data(&child))),
                            midi_clip: None,
                        }));
                    } else {
                        tasks.push(
                            self.send(Action::AddClip {
                                clip_id: child.id,
                                name: child.name,
                                track_name: track_name.clone(),
                                start: child.start,
                                length: child.length,
                                offset: child.offset,
                                input_channel: child.input_channel,
                                muted: child.muted,
                                reversed: child.reversed,
                                groove: child.groove.clone(),
                                gain_db: child.gain_db,
                                peaks_file: child.peaks_file,
                                kind,
                                fade_enabled: child.fade_enabled,
                                fade_in_samples: child.fade_in_samples,
                                fade_out_samples: child.fade_out_samples,
                                source_name: child.pitch_correction_source_name,
                                source_offset: child.pitch_correction_source_offset,
                                source_length: child.pitch_correction_source_length,
                                preview_name: child.pitch_correction_preview_name,
                                pitch_correction_points: child
                                    .pitch_correction_points
                                    .into_iter()
                                    .map(|point| maolan_engine::message::PitchCorrectionPointData {
                                        note_id: point.note_id,
                                        start_sample: point.start_sample,
                                        length_samples: point.length_samples,
                                        detected_midi_pitch: point.detected_midi_pitch,
                                        target_midi_pitch: point.target_midi_pitch,
                                        clarity: point.clarity,
                                    })
                                    .collect(),
                                pitch_correction_frame_likeness: child
                                    .pitch_correction_frame_likeness,
                                pitch_correction_inertia_ms: child.pitch_correction_inertia_ms,
                                pitch_correction_formant_compensation: child
                                    .pitch_correction_formant_compensation,
                                pitch_correction_detector: child.pitch_correction_detector,
                                pitch_correction_mode: child.pitch_correction_mode,
                                plugin_graph_json: child.plugin_graph_json,
                            }),
                        );
                    }
                }
            }
            Kind::MIDI => {
                let Some(group) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|track| track.name == track_name)
                    .and_then(|track| track.midi.clips.get(clip_idx))
                    .cloned()
                else {
                    return Task::none();
                };
                if !group.is_group() {
                    return Task::none();
                }
                tasks.push(self.send(Action::RemoveClip {
                    track_name: track_name.clone(),
                    kind,
                    clip_indices: vec![clip_idx],
                }));
                for mut child in group.grouped_clips {
                    child.start = child.start.saturating_add(group.start);
                    if child.is_group() {
                        tasks.push(self.send(Action::AddGroupedClip {
                            track_name: track_name.clone(),
                            kind,
                            audio_clip: None,
                            midi_clip: Some(Self::midi_clip_to_data(&child)),
                        }));
                    } else {
                        tasks.push(self.send(Action::AddClip {
                            clip_id: child.id,
                            name: child.name,
                            track_name: track_name.clone(),
                            start: child.start,
                            length: child.length,
                            offset: child.offset,
                            input_channel: child.input_channel,
                            muted: child.muted,
                            reversed: false,
                            groove: child.groove.clone(),
                            gain_db: 0.0,
                            peaks_file: None,
                            kind,
                            fade_enabled: true,
                            fade_in_samples: DEFAULT_FADE_SAMPLES,
                            fade_out_samples: DEFAULT_FADE_SAMPLES,
                            source_name: None,
                            source_offset: None,
                            source_length: None,
                            preview_name: None,
                            pitch_correction_points: vec![],
                            pitch_correction_frame_likeness: None,
                            pitch_correction_inertia_ms: None,
                            pitch_correction_formant_compensation: None,
                            pitch_correction_detector: Default::default(),
                            pitch_correction_mode: Default::default(),
                            plugin_graph_json: None,
                        }));
                    }
                }
            }
        }
        tasks.push(self.send(Action::EndHistoryGroup));
        {
            let mut state = self.state.write().expect("state lock poisoned");
            state.selected_clips.clear();
            state.clip_context_menu = None;
            state.message = "Ungrouped clip".to_string();
        }
        Task::batch(tasks)
    }
}
