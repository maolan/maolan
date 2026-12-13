use super::*;

impl Graph {
    pub(super) fn visible_track_names(
        &self,
        data: &StateData,
    ) -> std::collections::HashSet<String> {
        match self.effective_folder(data) {
            Some(folder) => {
                let mut names = std::collections::HashSet::new();
                for track in &data.tracks {
                    if track.parent_track.as_deref() == Some(&folder) {
                        names.insert(track.name.clone());
                    }
                }
                names
            }
            None => data
                .tracks
                .iter()
                .filter(|t| t.parent_track.is_none())
                .map(|t| t.name.clone())
                .collect(),
        }
    }

    pub(super) fn folder_track<'a>(&self, data: &'a StateData) -> Option<&'a crate::state::Track> {
        self.effective_folder(data)
            .and_then(|name| data.tracks.iter().find(|t| t.name == *name))
    }

    pub(super) fn folder_input_count(track: &crate::state::Track) -> usize {
        track.primary_audio_ins() + track.midi.ins + track.return_count()
    }

    pub(super) fn folder_output_count(track: &crate::state::Track) -> usize {
        track.primary_audio_outs() + track.midi.outs + track.send_count()
    }

    pub(super) fn folder_input_port_y(port_idx: usize, count: usize, bounds_height: f32) -> f32 {
        if count == 0 {
            return 0.0;
        }
        50.0 + ((bounds_height - 60.0) / (count + 1) as f32) * (port_idx + 1) as f32
    }

    pub(super) fn folder_output_port_y(port_idx: usize, count: usize, bounds_height: f32) -> f32 {
        Self::folder_input_port_y(port_idx, count, bounds_height)
    }

    pub(super) fn folder_input_port_position(
        track: &crate::state::Track,
        port_idx: usize,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Point {
        let count = Self::folder_input_count(track);
        Point::new(
            hw_width,
            Self::folder_input_port_y(port_idx, count, bounds.height),
        )
    }

    pub(super) fn folder_output_port_position(
        track: &crate::state::Track,
        port_idx: usize,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Point {
        let count = Self::folder_output_count(track);
        Point::new(
            bounds.width - hw_width,
            Self::folder_output_port_y(port_idx, count, bounds.height),
        )
    }

    pub(super) fn plugin_graph_node_port_position(
        &self,
        data: &StateData,
        node: &PluginGraphNode,
        port: usize,
        is_input: bool,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Option<Point> {
        match node {
            PluginGraphNode::TrackInput => self.folder_track(data).map(|t| {
                crate::connections::zoom::Viewport::new(data, bounds)
                    .world(Self::folder_input_port_position(t, port, bounds, hw_width))
            }),
            PluginGraphNode::TrackOutput => self.folder_track(data).map(|t| {
                crate::connections::zoom::Viewport::new(data, bounds)
                    .world(Self::folder_output_port_position(t, port, bounds, hw_width))
            }),
            _ => {
                let id = PluginGraph::plugin_node_instance_id(node)?;
                let plugin = data
                    .plugin_graph_plugins
                    .iter()
                    .find(|p| p.instance_id == id)?;
                let idx = data
                    .plugin_graph_plugins
                    .iter()
                    .position(|p| p.instance_id == id)?;
                let pos = Self::plugin_node_position(data, plugin, idx, bounds);
                Self::plugin_port_position(plugin, pos, port, is_input)
            }
        }
    }

    pub(super) fn plugin_graph_node_edge(node: &PluginGraphNode, is_input: bool) -> TrackPortEdge {
        match node {
            PluginGraphNode::TrackInput => TrackPortEdge::Right,
            PluginGraphNode::TrackOutput => TrackPortEdge::Left,
            _ => {
                if is_input {
                    TrackPortEdge::Left
                } else {
                    TrackPortEdge::Right
                }
            }
        }
    }

    pub(super) fn plugin_graph_preview_count(
        &self,
        data: &StateData,
        connecting: &PluginConnecting,
    ) -> usize {
        if !data.shift {
            return 1;
        }
        match &connecting.from_node {
            PluginGraphNode::TrackInput => self
                .folder_track(data)
                .map(|track| {
                    if connecting.kind == Kind::Audio {
                        track.primary_audio_ins()
                    } else {
                        track.midi.ins
                    }
                    .saturating_sub(connecting.from_port)
                })
                .unwrap_or(0)
                .max(1),
            PluginGraphNode::TrackOutput => self
                .folder_track(data)
                .map(|track| {
                    if connecting.kind == Kind::Audio {
                        track.primary_audio_outs()
                    } else {
                        track.midi.outs
                    }
                    .saturating_sub(connecting.from_port)
                })
                .unwrap_or(0)
                .max(1),
            node => PluginGraph::plugin_node_instance_id(node)
                .and_then(|id| {
                    data.plugin_graph_plugins
                        .iter()
                        .find(|p| p.instance_id == id)
                })
                .map(|plugin| {
                    if connecting.kind == Kind::Audio {
                        if connecting.is_input {
                            plugin.main_audio_inputs
                        } else {
                            plugin.main_audio_outputs
                        }
                    } else if connecting.is_input {
                        plugin.midi_inputs
                    } else {
                        plugin.midi_outputs
                    }
                    .saturating_sub(connecting.from_port)
                    .max(1)
                })
                .unwrap_or(1),
        }
    }

    pub(super) fn connectable_ref_to_plugin_node(ref_: &ConnectableRef) -> Option<PluginGraphNode> {
        match ref_ {
            ConnectableRef::TrackInput => Some(PluginGraphNode::TrackInput),
            ConnectableRef::TrackOutput => Some(PluginGraphNode::TrackOutput),
            ConnectableRef::ClapPlugin(id) => Some(PluginGraphNode::ClapPluginInstance(*id)),
            ConnectableRef::Vst3Plugin(id) => Some(PluginGraphNode::Vst3PluginInstance(*id)),
            #[cfg(target_os = "macos")]
            ConnectableRef::AuPlugin(id) => Some(PluginGraphNode::AuPluginInstance(*id)),
            #[cfg(unix)]
            ConnectableRef::Lv2Plugin(id) => Some(PluginGraphNode::Lv2PluginInstance(*id)),
            ConnectableRef::ChildTrack(_) => None,
        }
    }

    pub(super) fn connectable_port_position(
        &self,
        data: &StateData,
        ref_: &ConnectableRef,
        port: usize,
        is_input: bool,
        kind: Kind,
        bounds: Rectangle,
    ) -> Option<Point> {
        if let Some(node) = Self::connectable_ref_to_plugin_node(ref_) {
            return self.plugin_graph_node_port_position(
                data,
                &node,
                port,
                is_input,
                bounds,
                FOLDER_HW_WIDTH,
            );
        }
        let ConnectableRef::ChildTrack(name) = ref_ else {
            return None;
        };
        let track = data.tracks.iter().find(|t| &t.name == name)?;
        let size = Self::track_box_size(track);
        if is_input {
            let flat_port = Self::connection_port_index(track, kind, port, true);
            Some(Self::track_port_position(
                track,
                flat_port,
                track.position,
                size,
            ))
        } else {
            let flat_port = Self::connection_port_index(track, kind, port, false);
            Some(Self::track_output_port_position(
                track,
                flat_port,
                track.position,
                size,
            ))
        }
    }

    pub(super) fn connectable_port_edge(ref_: &ConnectableRef, is_input: bool) -> TrackPortEdge {
        match ref_ {
            ConnectableRef::ChildTrack(_) => {
                if is_input {
                    TrackPortEdge::Left
                } else {
                    TrackPortEdge::Right
                }
            }
            _ => {
                if let Some(node) = Self::connectable_ref_to_plugin_node(ref_) {
                    Self::plugin_graph_node_edge(&node, is_input)
                } else {
                    TrackPortEdge::Right
                }
            }
        }
    }

    pub(super) fn folder_plugin_port_hits(
        &self,
        data: &StateData,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Vec<PluginPortHit> {
        let mut hits = Vec::new();
        let Some(folder) = self.folder_track(data) else {
            return hits;
        };
        let in_count = Self::folder_input_count(folder);
        for port in 0..in_count {
            hits.push(PluginPortHit {
                node: PluginGraphNode::TrackInput,
                port,
                is_input: false,
                kind: Self::track_port_kind(folder, port, true),
                pos: crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::folder_input_port_position(folder, port, bounds, hw_width),
                ),
            });
        }
        let out_count = Self::folder_output_count(folder);
        for port in 0..out_count {
            hits.push(PluginPortHit {
                node: PluginGraphNode::TrackOutput,
                port,
                is_input: true,
                kind: Self::track_port_kind(folder, port, false),
                pos: crate::connections::zoom::Viewport::new(data, bounds).world(
                    Self::folder_output_port_position(folder, port, bounds, hw_width),
                ),
            });
        }
        hits
    }

    pub(super) fn plugin_port_hits(
        &self,
        data: &StateData,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Vec<PluginPortHit> {
        let mut hits = self.folder_plugin_port_hits(data, bounds, hw_width);
        for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate() {
            let pos = Self::plugin_node_position(data, plugin, idx, bounds);
            for port in 0..plugin.audio_inputs {
                if let Some(point) = Self::plugin_port_position(plugin, pos, port, true) {
                    hits.push(PluginPortHit {
                        node: plugin.node.clone(),
                        port,
                        is_input: true,
                        kind: Kind::Audio,
                        pos: point,
                    });
                }
            }
            for port in 0..plugin.midi_inputs {
                let flat = plugin.audio_inputs + port;
                if let Some(point) = Self::plugin_port_position(plugin, pos, flat, true) {
                    hits.push(PluginPortHit {
                        node: plugin.node.clone(),
                        port,
                        is_input: true,
                        kind: Kind::MIDI,
                        pos: point,
                    });
                }
            }
            for port in 0..plugin.audio_outputs {
                if let Some(point) = Self::plugin_port_position(plugin, pos, port, false) {
                    hits.push(PluginPortHit {
                        node: plugin.node.clone(),
                        port,
                        is_input: false,
                        kind: Kind::Audio,
                        pos: point,
                    });
                }
            }
            for port in 0..plugin.midi_outputs {
                let flat = plugin.audio_outputs + port;
                if let Some(point) = Self::plugin_port_position(plugin, pos, flat, false) {
                    hits.push(PluginPortHit {
                        node: plugin.node.clone(),
                        port,
                        is_input: false,
                        kind: Kind::MIDI,
                        pos: point,
                    });
                }
            }
        }
        hits
    }

    pub(super) fn plugin_only_port_hits(
        &self,
        data: &StateData,
        bounds: Rectangle,
        hw_width: f32,
    ) -> Vec<PluginPortHit> {
        self.plugin_port_hits(data, bounds, hw_width)
            .into_iter()
            .filter(|hit| {
                !matches!(
                    hit.node,
                    PluginGraphNode::TrackInput | PluginGraphNode::TrackOutput
                )
            })
            .collect()
    }

    pub(super) fn closest_plugin_port_hit(
        hits: &[PluginPortHit],
        cursor: Point,
        radius: f32,
        zoom: f32,
    ) -> Option<PluginPortHit> {
        hits.iter()
            .filter_map(|hit| {
                let dist = cursor.distance(hit.pos)
                    * if matches!(
                        hit.node,
                        PluginGraphNode::TrackInput | PluginGraphNode::TrackOutput
                    ) {
                        zoom
                    } else {
                        1.0
                    };
                (dist <= radius).then_some((dist, hit.clone()))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, hit)| hit)
    }

    pub(super) fn plugin_graph_connection_actions(
        &self,
        data: &StateData,
        from_node: PluginGraphNode,
        from_port: usize,
        to_node: PluginGraphNode,
        to_port: usize,
        kind: Kind,
    ) -> Option<Action<Message>> {
        if from_node == to_node && from_port == to_port {
            return None;
        }
        let track_name = self.effective_track_root(data)?;
        let track = data
            .plugin_graph_track
            .as_ref()
            .or(self.effective_folder(data).as_ref())
            .and_then(|name| data.tracks.iter().find(|t| &t.name == name));

        let parallel_count = if data.shift {
            let from_count = match &from_node {
                PluginGraphNode::TrackInput => track
                    .map(|t| {
                        if kind == Kind::Audio {
                            t.primary_audio_ins()
                        } else {
                            t.midi.ins
                        }
                    })
                    .unwrap_or(0),
                PluginGraphNode::TrackOutput => 0,
                node => PluginGraph::plugin_node_instance_id(node)
                    .and_then(|id| {
                        data.plugin_graph_plugins
                            .iter()
                            .find(|p| p.instance_id == id)
                    })
                    .map(|p| {
                        if kind == Kind::Audio {
                            p.main_audio_outputs
                        } else {
                            p.midi_outputs
                        }
                    })
                    .unwrap_or(0),
            };
            let to_count = match &to_node {
                PluginGraphNode::TrackOutput => track
                    .map(|t| {
                        if kind == Kind::Audio {
                            t.primary_audio_outs()
                        } else {
                            t.midi.outs
                        }
                    })
                    .unwrap_or(0),
                PluginGraphNode::TrackInput => 0,
                node => PluginGraph::plugin_node_instance_id(node)
                    .and_then(|id| {
                        data.plugin_graph_plugins
                            .iter()
                            .find(|p| p.instance_id == id)
                    })
                    .map(|p| {
                        if kind == Kind::Audio {
                            p.main_audio_inputs
                        } else {
                            p.midi_inputs
                        }
                    })
                    .unwrap_or(0),
            };
            from_count
                .saturating_sub(from_port)
                .min(to_count.saturating_sub(to_port))
                .max(1)
        } else {
            1
        };

        if data.plugin_graph_clip.is_some() {
            let mut connections = Vec::with_capacity(parallel_count);
            for offset in 0..parallel_count {
                connections.push(maolan_engine::message::PluginGraphConnection {
                    from_node: from_node.clone(),
                    from_port: from_port + offset,
                    to_node: to_node.clone(),
                    to_port: to_port + offset,
                    kind,
                });
            }
            return Some(Action::publish(Message::ClipConnectPlugins(connections)));
        }

        let mut actions = Vec::with_capacity(parallel_count);
        for offset in 0..parallel_count {
            let action = if kind == Kind::Audio {
                EngineAction::TrackConnectPluginAudio {
                    track_name: track_name.clone(),
                    from_node: from_node.clone(),
                    from_port: from_port + offset,
                    to_node: to_node.clone(),
                    to_port: to_port + offset,
                }
            } else {
                EngineAction::TrackConnectPluginMidi {
                    track_name: track_name.clone(),
                    from_node: from_node.clone(),
                    from_port: from_port + offset,
                    to_node: to_node.clone(),
                    to_port: to_port + offset,
                }
            };
            actions.push(action);
        }
        if actions.len() == 1 {
            Some(Action::publish(Message::Request(
                actions.into_iter().next().unwrap(),
            )))
        } else {
            Some(Action::publish(Message::RequestBatch(actions)))
        }
    }

    pub(super) fn plugin_node_to_connectable_ref(node: &PluginGraphNode) -> Option<ConnectableRef> {
        match node {
            PluginGraphNode::TrackInput => Some(ConnectableRef::TrackInput),
            PluginGraphNode::TrackOutput => Some(ConnectableRef::TrackOutput),
            PluginGraphNode::ClapPluginInstance(id) => Some(ConnectableRef::ClapPlugin(*id)),
            PluginGraphNode::Vst3PluginInstance(id) => Some(ConnectableRef::Vst3Plugin(*id)),
            #[cfg(target_os = "macos")]
            PluginGraphNode::AuPluginInstance(id) => Some(ConnectableRef::AuPlugin(*id)),
            #[cfg(unix)]
            PluginGraphNode::Lv2PluginInstance(id) => Some(ConnectableRef::Lv2Plugin(*id)),
        }
    }

    pub(super) fn connectable_port_count(
        &self,
        data: &StateData,
        connectable: &ConnectableRef,
        kind: Kind,
        is_output: bool,
    ) -> usize {
        match connectable {
            ConnectableRef::TrackInput | ConnectableRef::TrackOutput => {
                let folder = if let Some(name) = data.plugin_graph_track.as_deref() {
                    data.tracks.iter().find(|t| t.name == name)
                } else if let Some(name) = self.effective_folder(data) {
                    data.tracks.iter().find(|t| t.name == name)
                } else {
                    None
                };
                if let Some(folder) = folder {
                    if kind == Kind::Audio {
                        if is_output {
                            folder.primary_audio_outs()
                        } else {
                            folder.primary_audio_ins()
                        }
                    } else if is_output {
                        folder.midi.outs
                    } else {
                        folder.midi.ins
                    }
                } else {
                    0
                }
            }
            ConnectableRef::ChildTrack(name) => data
                .tracks
                .iter()
                .find(|t| t.name == *name)
                .map(|track| {
                    if kind == Kind::Audio {
                        if is_output {
                            track.primary_audio_outs()
                        } else {
                            track.primary_audio_ins()
                        }
                    } else if is_output {
                        track.midi.outs
                    } else {
                        track.midi.ins
                    }
                })
                .unwrap_or(0),
            #[cfg(target_os = "macos")]
            ConnectableRef::AuPlugin(id) => data
                .plugin_graph_plugins
                .iter()
                .find(|p| p.instance_id == *id)
                .map(|plugin| {
                    if kind == Kind::Audio {
                        if is_output {
                            plugin.main_audio_outputs
                        } else {
                            plugin.main_audio_inputs
                        }
                    } else if is_output {
                        plugin.midi_outputs
                    } else {
                        plugin.midi_inputs
                    }
                })
                .unwrap_or(0),
            ConnectableRef::ClapPlugin(id) | ConnectableRef::Vst3Plugin(id) => data
                .plugin_graph_plugins
                .iter()
                .find(|p| p.instance_id == *id)
                .map(|plugin| {
                    if kind == Kind::Audio {
                        if is_output {
                            plugin.main_audio_outputs
                        } else {
                            plugin.main_audio_inputs
                        }
                    } else if is_output {
                        plugin.midi_outputs
                    } else {
                        plugin.midi_inputs
                    }
                })
                .unwrap_or(0),
            #[cfg(unix)]
            ConnectableRef::Lv2Plugin(id) => data
                .plugin_graph_plugins
                .iter()
                .find(|p| p.instance_id == *id)
                .map(|plugin| {
                    if kind == Kind::Audio {
                        if is_output {
                            plugin.main_audio_outputs
                        } else {
                            plugin.main_audio_inputs
                        }
                    } else if is_output {
                        plugin.midi_outputs
                    } else {
                        plugin.midi_inputs
                    }
                })
                .unwrap_or(0),
        }
    }

    pub(super) fn connectable_connection_actions(
        &self,
        data: &StateData,
        from: ConnectableRef,
        from_port: usize,
        to: ConnectableRef,
        to_port: usize,
        kind: Kind,
    ) -> Option<Action<Message>> {
        if from == to && from_port == to_port {
            return None;
        }
        let track_name = self.effective_track_root(data)?;

        let parallel_count = if data.shift {
            let from_count = self.connectable_port_count(data, &from, kind, true);
            let to_count = self.connectable_port_count(data, &to, kind, false);
            from_count
                .saturating_sub(from_port)
                .min(to_count.saturating_sub(to_port))
                .max(1)
        } else {
            1
        };

        let mut actions = Vec::with_capacity(parallel_count);
        for offset in 0..parallel_count {
            let action = if kind == Kind::Audio {
                EngineAction::TrackConnectAudio {
                    track_name: track_name.clone(),
                    from: from.clone(),
                    from_port: from_port + offset,
                    to: to.clone(),
                    to_port: to_port + offset,
                }
            } else {
                EngineAction::TrackConnectMidi {
                    track_name: track_name.clone(),
                    from: from.clone(),
                    from_port: from_port + offset,
                    to: to.clone(),
                    to_port: to_port + offset,
                }
            };
            actions.push(action);
        }

        if actions.len() == 1 {
            Some(Action::publish(Message::Request(
                actions.into_iter().next().unwrap(),
            )))
        } else {
            Some(Action::publish(Message::RequestBatch(actions)))
        }
    }
}
