use super::*;

impl Maolan {
    /// Removes selected plugins/connections from the currently open track plugin graph,
    /// returning `Some(task)` if anything was selected.
    pub(super) fn remove_selected_track_plugin_graph_items(&self) -> Option<Task<Message>> {
        let (
            track_name,
            selected_plugins,
            selected_indices,
            connections,
            selected_connectable,
            connectable_connections,
        ) = {
            let state = self.state.read().expect("state lock poisoned");
            (
                state.plugin_graph_track.clone(),
                state.plugin_graph_selected_plugins.clone(),
                state.plugin_graph_selected_connections.clone(),
                state.plugin_graph_connections.clone(),
                state.plugin_graph_selected_connectable_connections.clone(),
                state.connectable_connections.clone(),
            )
        };
        let track_name = track_name?;
        if !selected_plugins.is_empty() {
            let mut tasks = Vec::new();
            let mut state = self.state.write().expect("state lock poisoned");
            let plugins_to_remove: Vec<usize> = selected_plugins.iter().copied().collect();
            for instance_id in plugins_to_remove {
                let selected_node = state
                    .plugin_graph_plugins
                    .iter()
                    .find(|p| p.instance_id == instance_id)
                    .map(|p| p.node.clone());
                if let Some(node) = selected_node {
                    let task = match node {
                        #[cfg(unix)]
                        PluginGraphNode::Lv2PluginInstance(_) => {
                            self.send(Action::TrackUnloadLv2PluginInstance {
                                track_name: track_name.clone(),
                                instance_id,
                            })
                        }
                        PluginGraphNode::Vst3PluginInstance(_) => {
                            self.send(Action::TrackUnloadVst3PluginInstance {
                                track_name: track_name.clone(),
                                instance_id,
                            })
                        }
                        #[cfg(target_os = "macos")]
                        PluginGraphNode::AuPluginInstance(_) => {
                            self.send(Action::TrackUnloadAuPluginInstance {
                                track_name: track_name.clone(),
                                instance_id,
                            })
                        }
                        PluginGraphNode::ClapPluginInstance(_) => {
                            self.send(Action::TrackUnloadClapPluginInstance {
                                track_name: track_name.clone(),
                                instance_id,
                            })
                        }
                        PluginGraphNode::TrackInput | PluginGraphNode::TrackOutput => Task::none(),
                    };
                    tasks.push(task);
                }
            }
            state.plugin_graph_selected_plugins.clear();
            state.plugin_graph_selected_connections.clear();
            state.plugin_graph_selected_connectable_connections.clear();
            return Some(Task::batch(tasks));
        }
        if !selected_indices.is_empty() {
            let actions = connections::selection::plugin_disconnect_actions(
                &track_name,
                &connections,
                &selected_indices,
            );
            let tasks = actions
                .into_iter()
                .map(|a| self.send(a))
                .collect::<Vec<_>>();
            let mut state = self.state.write().expect("state lock poisoned");
            state.plugin_graph_selected_connections.clear();
            state.plugin_graph_selected_plugins.clear();
            state.plugin_graph_selected_connectable_connections.clear();
            return Some(Task::batch(tasks));
        }
        if !selected_connectable.is_empty() {
            let actions = connections::selection::connectable_disconnect_actions(
                &track_name,
                &connectable_connections,
                &selected_connectable,
            );
            let tasks = actions
                .into_iter()
                .map(|a| self.send(a))
                .collect::<Vec<_>>();
            let mut state = self.state.write().expect("state lock poisoned");
            state.plugin_graph_selected_connectable_connections.clear();
            state.plugin_graph_selected_connections.clear();
            state.plugin_graph_selected_plugins.clear();
            return Some(Task::batch(tasks));
        }
        None
    }

    pub(super) fn toggle_selected_plugin_bypass(&mut self) -> Task<Message> {
        let (
            track_name,
            clip_graph_open,
            selected_plugins,
            plugin_graph_plugins,
            plugin_graph_connections,
        ) = {
            let state = self.state.read().expect("state lock poisoned");
            (
                state.plugin_graph_track.clone(),
                state.plugin_graph_clip.is_some(),
                state.plugin_graph_selected_plugins.clone(),
                state.plugin_graph_plugins.clone(),
                state.plugin_graph_connections.clone(),
            )
        };
        let Some(track_name) = track_name else {
            return Task::none();
        };
        if selected_plugins.is_empty() {
            return Task::none();
        }

        if clip_graph_open {
            let mut state = self.state.write().expect("state lock poisoned");
            let mut changed = false;
            let selected_plugins = state.plugin_graph_selected_plugins.clone();
            for plugin in &mut state.plugin_graph_plugins {
                if selected_plugins.contains(&plugin.instance_id) {
                    plugin.bypassed = !plugin.bypassed;
                    changed = true;
                }
            }
            if !changed {
                return Task::none();
            }
            let sync = Self::save_open_clip_plugin_graph(&mut state);
            drop(state);
            self.session_ops.has_unsaved_changes = true;
            return sync.map_or_else(Task::none, |action| self.send(action));
        }

        let actions = selected_plugins
            .into_iter()
            .filter_map(|instance_id| {
                plugin_graph_plugins
                    .iter()
                    .find(|plugin| plugin.instance_id == instance_id)
                    .map(|plugin| Action::TrackSetPluginBypassed {
                        track_name: track_name.clone(),
                        instance_id,
                        format: plugin.format.clone(),
                        bypassed: !plugin.bypassed,
                    })
            })
            .collect::<Vec<_>>();
        if actions.is_empty() {
            return Task::none();
        }

        let mut state = self.state.write().expect("state lock poisoned");
        for action in &actions {
            if let Action::TrackSetPluginBypassed {
                instance_id,
                bypassed,
                ..
            } = action
                && let Some(plugin) = state
                    .plugin_graph_plugins
                    .iter_mut()
                    .find(|plugin| plugin.instance_id == *instance_id)
            {
                plugin.bypassed = *bypassed;
            }
        }
        let current_plugins = state.plugin_graph_plugins.clone();
        if let Some((plugins, _)) = state.plugin_graphs_by_track.get_mut(&track_name) {
            for action in &actions {
                if let Action::TrackSetPluginBypassed {
                    instance_id,
                    bypassed,
                    ..
                } = action
                    && let Some(plugin) = plugins
                        .iter_mut()
                        .find(|plugin| plugin.instance_id == *instance_id)
                {
                    plugin.bypassed = *bypassed;
                }
            }
        } else {
            state.plugin_graphs_by_track.insert(
                track_name.clone(),
                (current_plugins, plugin_graph_connections),
            );
        }
        drop(state);

        self.session_ops.has_unsaved_changes = true;
        Task::batch(actions.into_iter().map(|action| self.send(action)))
    }

    pub(super) fn clip_edge_snap_threshold_samples(&self) -> f32 {
        (CLIP_EDGE_SNAP_THRESHOLD_PX / self.pixels_per_sample().max(1.0e-6)).max(1.0)
    }

    pub(super) fn nearest_clip_edge_sample(
        raw_edge: f32,
        snapped_edge: f32,
        threshold_samples: f32,
        candidate_edges: impl IntoIterator<Item = (crate::state::ClipId, usize)>,
    ) -> (f32, Option<crate::state::ClipId>, Vec<crate::state::ClipId>) {
        let mut best: Option<(f32, f32, crate::state::ClipId)> = None;
        let mut matched_targets = Vec::new();

        for (clip_id, edge) in candidate_edges {
            let edge = edge as f32;
            let distance = (raw_edge - edge).abs();
            if distance > threshold_samples {
                continue;
            }
            if !matched_targets.contains(&clip_id) {
                matched_targets.push(clip_id.clone());
            }

            let replace = match best {
                None => true,
                Some((best_distance, best_edge, _)) => {
                    distance < best_distance
                        || (distance == best_distance
                            && (edge - snapped_edge).abs() < (best_edge - snapped_edge).abs())
                }
            };

            if replace {
                best = Some((distance, edge, clip_id));
            }
        }

        if let Some((_, edge, clip_id)) = best {
            (edge.max(0.0), Some(clip_id), matched_targets)
        } else {
            (snapped_edge.max(0.0), None, matched_targets)
        }
    }

    pub(super) fn snapped_clip_move_start(
        raw_start: f32,
        clip_length: f32,
        snapped_start: f32,
        threshold_samples: f32,
        candidate_edges: impl IntoIterator<Item = (crate::state::ClipId, usize)>,
    ) -> (f32, Option<crate::state::ClipId>, Vec<crate::state::ClipId>) {
        let raw_end = raw_start + clip_length;
        let mut best: Option<(f32, f32, crate::state::ClipId)> = None;
        let mut matched_targets = Vec::new();

        for (clip_id, edge) in candidate_edges {
            let edge = edge as f32;
            let candidates = [(raw_start, edge), (raw_end, edge - clip_length)];

            for (raw_edge, snapped_start_candidate) in candidates {
                if snapped_start_candidate < 0.0 {
                    continue;
                }
                let distance = (raw_edge - edge).abs();
                if distance > threshold_samples {
                    continue;
                }
                if !matched_targets.contains(&clip_id) {
                    matched_targets.push(clip_id.clone());
                }

                let replace = match best {
                    None => true,
                    Some((best_distance, best_start, _)) => {
                        distance < best_distance
                            || (distance == best_distance
                                && (snapped_start_candidate - snapped_start).abs()
                                    < (best_start - snapped_start).abs())
                    }
                };

                if replace {
                    best = Some((distance, snapped_start_candidate, clip_id.clone()));
                }
            }
        }

        if let Some((_, start, clip_id)) = best {
            (start.max(0.0), Some(clip_id), matched_targets)
        } else {
            (snapped_start.max(0.0), None, matched_targets)
        }
    }

    pub(super) fn clip_snap_edges(
        &self,
        excluded_clips: &[crate::state::ClipId],
    ) -> Vec<(crate::state::ClipId, usize)> {
        let state = self.state.read().expect("state lock poisoned");
        state
            .tracks
            .iter()
            .flat_map(|track| {
                let audio = track
                    .audio
                    .clips
                    .iter()
                    .enumerate()
                    .filter_map(|(clip_idx, clip)| {
                        let clip_id = crate::state::ClipId {
                            track_idx: track.name.clone(),
                            clip_idx,
                            kind: Kind::Audio,
                        };
                        (!excluded_clips.contains(&clip_id)).then_some([
                            (clip_id.clone(), clip.start),
                            (clip_id, clip.start.saturating_add(clip.length)),
                        ])
                    });
                let midi = track
                    .midi
                    .clips
                    .iter()
                    .enumerate()
                    .filter_map(|(clip_idx, clip)| {
                        let clip_id = crate::state::ClipId {
                            track_idx: track.name.clone(),
                            clip_idx,
                            kind: Kind::MIDI,
                        };
                        (!excluded_clips.contains(&clip_id)).then_some([
                            (clip_id.clone(), clip.start),
                            (clip_id, clip.start.saturating_add(clip.length)),
                        ])
                    });
                audio.chain(midi)
            })
            .flatten()
            .collect()
    }

    pub(super) fn move_clip_snap_adjust_and_target(
        &self,
        args: MoveClipSnapArgs<'_>,
    ) -> (f32, Option<crate::state::ClipId>, Vec<crate::state::ClipId>) {
        let MoveClipSnapArgs {
            kind,
            from_track_name,
            clip_index,
            offset,
            group_drag_active,
            selected_group,
            copy,
        } = args;
        // NoSnap disables all snapping. Grid modes snap to the grid; Clips
        // mode snaps to clip edges instead of the grid (edge candidates are
        // only gathered in that mode).
        if matches!(self.timing.snap_mode, crate::message::SnapMode::NoSnap) {
            return (0.0, None, Vec::new());
        }

        let excluded_clips = if !copy {
            if group_drag_active {
                selected_group.to_vec()
            } else {
                vec![crate::state::ClipId {
                    track_idx: from_track_name.to_string(),
                    clip_idx: clip_index,
                    kind,
                }]
            }
        } else {
            Vec::new()
        };
        let candidate_edges = if self.timing.clip_edge_snap_enabled() {
            self.clip_snap_edges(&excluded_clips)
        } else {
            Vec::new()
        };
        let clip_edge_snap_threshold_samples = self.clip_edge_snap_threshold_samples();
        let state = self.state.read().expect("state lock poisoned");
        let source = state
            .tracks
            .iter()
            .find(|track| track.name == from_track_name)
            .and_then(|track| match kind {
                Kind::Audio => track
                    .audio
                    .clips
                    .get(clip_index)
                    .map(|clip| (clip.start as f32, clip.length as f32)),
                Kind::MIDI => track
                    .midi
                    .clips
                    .get(clip_index)
                    .map(|clip| (clip.start as f32, clip.length as f32)),
            });
        let Some((clip_start, clip_length)) = source else {
            return (0.0, None, Vec::new());
        };
        let raw_start = clip_start + offset;
        let samples_per_beat = self.transport.samples_per_beat(&self.state);
        let samples_per_bar = self.transport.samples_per_bar(&self.state);
        let snapped_start = self.timing.snap_sample_to_bar_drag(
            raw_start,
            offset,
            samples_per_beat,
            samples_per_bar,
        ) as f32;
        let (resolved_start, snap_target, snap_targets) = Self::snapped_clip_move_start(
            raw_start,
            clip_length,
            snapped_start,
            clip_edge_snap_threshold_samples,
            candidate_edges,
        );
        let resolved_start = if raw_start < 0.0 {
            resolved_start.min(snapped_start)
        } else {
            resolved_start
        };
        (resolved_start - raw_start, snap_target, snap_targets)
    }

    pub(super) fn timeline_clip_move(
        source: &crate::state::Track,
        kind: Kind,
        clip_index: usize,
        to_track: &str,
        offset_samples: f32,
        input_channel: usize,
        copy: bool,
    ) -> Option<Action> {
        let (start, lane) = match kind {
            Kind::Audio => source
                .audio
                .clips
                .get(clip_index)
                .map(|c| (c.start, c.input_channel)),
            Kind::MIDI => source
                .midi
                .clips
                .get(clip_index)
                .map(|c| (c.start, c.input_channel)),
        }?;
        let sample_offset = (start as f64 + f64::from(offset_samples)).max(0.0).round() as usize;
        if !copy && source.name == to_track && (start, lane) == (sample_offset, input_channel) {
            return None;
        }
        Some(Action::ClipMove {
            kind,
            from: ClipMoveFrom {
                track_name: source.name.clone(),
                clip_index,
            },
            to: ClipMoveTo {
                track_name: to_track.to_owned(),
                sample_offset,
                input_channel,
            },
            copy,
        })
    }
}
