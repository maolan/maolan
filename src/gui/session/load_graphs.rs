use super::*;

impl Maolan {
    pub(in crate::gui) fn restore_saved_graphs(&mut self, session: &Value) {
        #[cfg(unix)]
        if let Some(graphs) = session.get("graphs").and_then(Value::as_object) {
            let (lv2_plugins, vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (
                    state.lv2_plugins.clone(),
                    state.vst3_plugins.clone(),
                    state.clap_plugins.clone(),
                )
            };
            #[cfg(target_os = "macos")]
            let au_plugins = self
                .state
                .read()
                .expect("state lock poisoned")
                .au_plugins
                .clone();
            #[cfg(not(target_os = "macos"))]
            let au_plugins = [];
            let snapshots = graphs
                .iter()
                .filter_map(|(track_name, graph)| {
                    let snapshot = Self::plugin_graph_snapshot_from_json(
                        Some(graph),
                        &lv2_plugins,
                        &vst3_plugins,
                        &clap_plugins,
                        &au_plugins,
                    );
                    (!snapshot.0.is_empty() || !snapshot.1.is_empty())
                        .then(|| (track_name.clone(), snapshot))
                })
                .collect::<std::collections::HashMap<_, _>>();
            self.state
                .write()
                .expect("state lock poisoned")
                .plugin_graphs_by_track
                .extend(snapshots);
            let mut connectable = self.state.write().expect("state lock poisoned");
            for (track_name, graph) in graphs {
                let snapshot = Self::plugin_graph_snapshot_from_json(
                    Some(graph),
                    &lv2_plugins,
                    &vst3_plugins,
                    &clap_plugins,
                    &au_plugins,
                );
                let id_to_index: std::collections::HashMap<usize, usize> = snapshot
                    .0
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let index_to_id: std::collections::HashMap<usize, usize> =
                    id_to_index.iter().map(|(&id, &idx)| (idx, id)).collect();
                let conns = Self::connectable_connections_from_json(
                    &graph["connectable_connections"],
                    &index_to_id,
                );
                if !conns.is_empty() {
                    connectable
                        .connectable_connections_by_track
                        .insert(track_name.clone(), conns);
                }
                let controllers = Self::visible_controllers_from_json(
                    &graph["visible_controllers"],
                    &index_to_id,
                );
                if !controllers.is_empty() {
                    connectable
                        .plugin_graph_visible_controllers
                        .insert(track_name.clone(), controllers);
                }
                let positions =
                    Self::plugin_positions_from_json(&graph["plugin_positions"], &index_to_id);
                if !positions.is_empty() {
                    connectable
                        .plugin_graph_plugin_positions
                        .insert(track_name.clone(), positions);
                }
            }
        }
        #[cfg(not(unix))]
        if let Some(graphs) = session.get("graphs").and_then(Value::as_object) {
            let (vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (state.vst3_plugins.clone(), state.clap_plugins.clone())
            };
            let snapshots = graphs
                .iter()
                .filter_map(|(track_name, graph)| {
                    let snapshot = Self::plugin_graph_snapshot_from_json(
                        Some(graph),
                        &vst3_plugins,
                        &clap_plugins,
                    );
                    (!snapshot.0.is_empty() || !snapshot.1.is_empty())
                        .then(|| (track_name.clone(), snapshot))
                })
                .collect::<std::collections::HashMap<_, _>>();
            self.state
                .write()
                .expect("state lock poisoned")
                .plugin_graphs_by_track
                .extend(snapshots);
            let mut connectable = self.state.write().expect("state lock poisoned");
            for (track_name, graph) in graphs {
                let snapshot = Self::plugin_graph_snapshot_from_json(
                    Some(graph),
                    &vst3_plugins,
                    &clap_plugins,
                );
                let id_to_index: std::collections::HashMap<usize, usize> = snapshot
                    .0
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let index_to_id: std::collections::HashMap<usize, usize> =
                    id_to_index.iter().map(|(&id, &idx)| (idx, id)).collect();
                let conns = Self::connectable_connections_from_json(
                    &graph["connectable_connections"],
                    &index_to_id,
                );
                if !conns.is_empty() {
                    connectable
                        .connectable_connections_by_track
                        .insert(track_name.clone(), conns);
                }
                let controllers = Self::visible_controllers_from_json(
                    &graph["visible_controllers"],
                    &index_to_id,
                );
                if !controllers.is_empty() {
                    connectable
                        .plugin_graph_visible_controllers
                        .insert(track_name.clone(), controllers);
                }
                let positions =
                    Self::plugin_positions_from_json(&graph["plugin_positions"], &index_to_id);
                if !positions.is_empty() {
                    connectable
                        .plugin_graph_plugin_positions
                        .insert(track_name.clone(), positions);
                }
            }
        }
    }
}
