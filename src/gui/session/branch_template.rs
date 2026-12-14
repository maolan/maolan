use super::*;

impl Maolan {
    pub(in crate::gui) fn copy_track_from_branch(
        &self,
        session_root: &std::path::Path,
        source_branch: &str,
        source_track_name: &str,
    ) -> Result<Task<Message>, String> {
        use std::collections::HashSet;
        use std::fs::File;
        use std::io::BufReader;

        let current_path = session_root.join(format!("{}.json", self.session_branch));
        let source_path = session_root.join(format!("{}.json", source_branch));

        let current_json: serde_json::Value = {
            let file = File::open(&current_path)
                .map_err(|e| format!("Failed to open current branch: {e}"))?;
            serde_json::from_reader(BufReader::new(file))
                .map_err(|e| format!("Failed to parse current branch: {e}"))?
        };
        let source_json: serde_json::Value = {
            let file = File::open(&source_path)
                .map_err(|e| format!("Failed to open source branch: {e}"))?;
            serde_json::from_reader(BufReader::new(file))
                .map_err(|e| format!("Failed to parse source branch: {e}"))?
        };

        let source_tracks = source_json
            .get("tracks")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No tracks in source branch".to_string())?;
        let source_track = source_tracks
            .iter()
            .find(|t| t.get("name").and_then(|v| v.as_str()) == Some(source_track_name))
            .ok_or_else(|| {
                format!(
                    "Track '{}' not found in branch '{}'",
                    source_track_name, source_branch
                )
            })?
            .clone();

        let current_tracks = current_json
            .get("tracks")
            .and_then(|v| v.as_array())
            .ok_or_else(|| "No tracks in current branch".to_string())?;
        let existing_names: HashSet<String> = current_tracks
            .iter()
            .filter_map(|t| t.get("name").and_then(|v| v.as_str()).map(String::from))
            .collect();

        let target_name = if existing_names.contains(source_track_name) {
            let mut n = 2;
            loop {
                let candidate = format!("{} {}", source_track_name, n);
                if !existing_names.contains(&candidate) {
                    break candidate;
                }
                n += 1;
            }
        } else {
            source_track_name.to_string()
        };

        let mut target_track = source_track;
        if let Some(obj) = target_track.as_object_mut() {
            obj.insert(
                "name".to_string(),
                serde_json::Value::String(target_name.clone()),
            );
        }

        let mut new_current = current_json;

        if let Some(tracks) = new_current.get_mut("tracks").and_then(|v| v.as_array_mut()) {
            tracks.push(target_track);
        }

        if let Some(graphs) = source_json.get("graphs").and_then(|v| v.as_object())
            && let Some(track_graph) = graphs.get(source_track_name)
            && let Some(new_graphs) = new_current
                .get_mut("graphs")
                .and_then(|v| v.as_object_mut())
        {
            new_graphs.insert(target_name.clone(), track_graph.clone());
        }

        let current_connections = new_current
            .get_mut("connections")
            .and_then(|v| v.as_array_mut())
            .ok_or_else(|| "No connections in current branch".to_string())?;

        let existing_conns: HashSet<String> =
            current_connections.iter().map(|c| c.to_string()).collect();

        if let Some(connections) = source_json.get("connections").and_then(|v| v.as_array()) {
            for conn in connections {
                let Some(conn_obj) = conn.as_object() else {
                    continue;
                };
                let from_track = conn_obj.get("from_track").and_then(|v| v.as_str());
                let to_track = conn_obj.get("to_track").and_then(|v| v.as_str());

                let involves_source =
                    from_track == Some(source_track_name) || to_track == Some(source_track_name);
                if !involves_source {
                    continue;
                }

                let other_track = if from_track == Some(source_track_name) {
                    to_track
                } else {
                    from_track
                };
                let other_exists = other_track
                    .map(|name| existing_names.contains(name))
                    .unwrap_or(true);
                if !other_exists {
                    continue;
                }

                let mut new_conn = conn.clone();
                if let Some(new_conn_obj) = new_conn.as_object_mut() {
                    if from_track == Some(source_track_name) {
                        new_conn_obj.insert(
                            "from_track".to_string(),
                            serde_json::Value::String(target_name.clone()),
                        );
                    }
                    if to_track == Some(source_track_name) {
                        new_conn_obj.insert(
                            "to_track".to_string(),
                            serde_json::Value::String(target_name.clone()),
                        );
                    }
                }

                let conn_str = new_conn.to_string();
                if !existing_conns.contains(&conn_str) {
                    current_connections.push(new_conn);
                }
            }
        }

        let file = File::create(&current_path)
            .map_err(|e| format!("Failed to write current branch: {e}"))?;
        serde_json::to_writer_pretty(file, &new_current)
            .map_err(|e| format!("Failed to serialize current branch: {e}"))?;

        let session_root = session_root.to_path_buf();
        Ok(Task::perform(
            async move { session_root },
            crate::message::Message::LoadSessionPath,
        ))
    }

    pub(in crate::gui) fn collect_folder_member_names(&self, root_name: &str) -> Vec<String> {
        let state = self.state.read().expect("state lock poisoned");
        let mut result = vec![root_name.to_string()];
        let mut i = 0;
        while i < result.len() {
            let parent = result[i].clone();
            for track in &state.tracks {
                if track.parent_track.as_deref() == Some(&parent) && !result.contains(&track.name) {
                    result.push(track.name.clone());
                }
            }
            i += 1;
        }
        result
    }

    pub(in crate::gui) fn track_template_json(
        &self,
        track_name: &str,
        state: &crate::state::StateData,
    ) -> Option<Value> {
        let track = state.tracks.iter().find(|t| t.name == track_name)?;

        let mut track_json = serde_json::to_value(track).ok()?;
        if let Some(audio) = track_json.get_mut("audio").and_then(Value::as_object_mut) {
            audio.insert("clips".to_string(), Value::Array(vec![]));
        }
        if let Some(midi) = track_json.get_mut("midi").and_then(Value::as_object_mut) {
            midi.insert("clips".to_string(), Value::Array(vec![]));
        }

        let graph = {
            if let Some((plugins, connections)) = state.plugin_graphs_by_track.get(track_name) {
                let id_to_index: std::collections::HashMap<usize, usize> = plugins
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let plugins_json: Vec<Value> = plugins
                    .iter()
                    .map(|p| {
                        let state_json = p.state.clone().unwrap_or(Value::Null);
                        json!({"format": p.format, "uri": Self::plugin_save_uri(p), "state": state_json})
                    })
                    .collect();
                let conns_json: Vec<Value> = connections
                    .iter()
                    .filter_map(|c| {
                        let from_node = Self::plugin_node_to_json(&c.from_node, &id_to_index)?;
                        let to_node = Self::plugin_node_to_json(&c.to_node, &id_to_index)?;
                        Some(json!({
                            "from_node": from_node,
                            "from_port": c.from_port,
                            "to_node": to_node,
                            "to_port": c.to_port,
                            "kind": Self::kind_to_json(c.kind),
                        }))
                    })
                    .collect();
                let connectable_conns_json: Vec<Value> = state
                    .connectable_connections_by_track
                    .get(track_name)
                    .map(|conns| {
                        conns
                            .iter()
                            .filter(|c| Self::is_user_connectable_connection(c))
                            .filter_map(|c| Self::connectable_connection_to_json(c, &id_to_index))
                            .collect()
                    })
                    .unwrap_or_default();
                let disabled_defaults_json: Vec<Value> = state
                    .connectable_connections_by_track
                    .get(track_name)
                    .and_then(|actual| {
                        state
                            .tracks
                            .iter()
                            .find(|t| t.name == track_name)
                            .map(|folder| {
                                Self::disabled_default_connections_json(
                                    folder,
                                    &state.tracks,
                                    actual,
                                )
                            })
                    })
                    .unwrap_or_default();
                let visible_controllers = Self::visible_controllers_to_json(
                    &state.plugin_graph_visible_controllers,
                    track_name,
                    &id_to_index,
                );
                json!({
                    "plugins": plugins_json,
                    "connections": conns_json,
                    "connectable_connections": connectable_conns_json,
                    "disabled_default_connections": disabled_defaults_json,
                    "visible_controllers": visible_controllers,
                })
            } else {
                Value::Null
            }
        };

        Some(json!({
            "track": track_json,
            "graph": graph,
        }))
    }

    pub(in crate::gui) fn build_folder_template_children(
        &self,
        parent_name: &str,
        state: &crate::state::StateData,
    ) -> Vec<Value> {
        state
            .tracks
            .iter()
            .filter(|t| t.parent_track.as_deref() == Some(parent_name))
            .map(|child| {
                let mut value = self
                    .track_template_json(&child.name, state)
                    .unwrap_or(Value::Null);
                if let Some(obj) = value.as_object_mut() {
                    let children = self.build_folder_template_children(&child.name, state);
                    if !children.is_empty() {
                        obj.insert("children".to_string(), Value::Array(children));
                    }
                }
                value
            })
            .collect()
    }

    pub(in crate::gui) fn collect_track_template_resources(
        &mut self,
        track_name: &str,
        path: String,
    ) -> Task<Message> {
        if self.pending.collect_to_session_operation.is_some() {
            self.state.write().expect("state lock poisoned").message =
                "A plugin resource collection is already in progress".to_string();
            return Task::none();
        }

        let member_names: std::collections::HashSet<String> = self
            .collect_folder_member_names(track_name)
            .into_iter()
            .collect();
        let clap_refs = {
            let state = self.state.read().expect("state lock poisoned");
            member_names
                .iter()
                .flat_map(|name| {
                    state
                        .plugin_graphs_by_track
                        .get(name)
                        .into_iter()
                        .flat_map(|(plugins, _)| plugins.iter())
                        .filter(|plugin| plugin.format.eq_ignore_ascii_case("CLAP"))
                        .map(|plugin| PluginInstanceRef::Track {
                            track_name: name.clone(),
                            instance_id: plugin.instance_id,
                        })
                })
                .collect::<std::collections::HashSet<_>>()
        };

        if clap_refs.is_empty() {
            return self.save_track_as_template(track_name, path);
        }

        let template_root = PathBuf::from(&path);
        let data_dir = template_root.join("data");
        if let Err(error) = fs::create_dir_all(&data_dir) {
            self.state.write().expect("state lock poisoned").message =
                format!("Failed to create template data directory: {error}");
            return Task::none();
        }

        self.pending.collect_to_session_operation = Some(CollectToSessionOperation {
            session_root: template_root,
            data_dir: data_dir.clone(),
            pending_clap_refs: clap_refs.clone(),
            pending_state_refs: Default::default(),
            copied_files: HashMap::new(),
            groove_count: 0,
            finish: CollectResourceFinish::SaveTrackTemplate {
                track_name: track_name.to_string(),
                path,
            },
        });

        for plugin_ref in &clap_refs {
            Self::send_clap_collect_resources_action(plugin_ref, &data_dir);
        }
        self.state.write().expect("state lock poisoned").message =
            format!("Collecting plugin files for track template '{track_name}'...");
        Task::none()
    }

    pub(in crate::gui) fn save_track_as_template(
        &self,
        track_name: &str,
        path: String,
    ) -> Task<Message> {
        let result = (|| -> std::io::Result<()> {
            let template_root = PathBuf::from(&path);
            fs::create_dir_all(&path)?;
            fs::create_dir_all(template_root.join("plugins"))?;

            let mut p = template_root.clone();
            p.push("track.json");
            let file = File::create(&p)?;

            let state = self.state.read().expect("state lock poisoned");

            let track = state
                .tracks
                .iter()
                .find(|t| t.name == track_name)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Track not found"))?;

            let mut result = self
                .track_template_json(track_name, &state)
                .unwrap_or(Value::Null);

            if track.is_folder {
                if let Some(obj) = result.as_object_mut() {
                    let children = self.build_folder_template_children(track_name, &state);
                    if !children.is_empty() {
                        obj.insert("children".to_string(), Value::Array(children));
                    }

                    let member_names: std::collections::HashSet<String> = self
                        .collect_folder_member_names(track_name)
                        .into_iter()
                        .collect();
                    let internal_connections: Vec<&crate::state::Connection> = state
                        .connections
                        .iter()
                        .filter(|c| {
                            member_names.contains(&c.from_track)
                                && member_names.contains(&c.to_track)
                        })
                        .collect();
                    obj.insert(
                        "connections".to_string(),
                        serde_json::to_value(internal_connections).unwrap_or(Value::Array(vec![])),
                    );
                }
            } else {
                let track_connections: Vec<&crate::state::Connection> = state
                    .connections
                    .iter()
                    .filter(|c| c.from_track == track_name || c.to_track == track_name)
                    .collect();
                if let Some(obj) = result.as_object_mut() {
                    obj.insert(
                        "connections".to_string(),
                        serde_json::to_value(track_connections).unwrap_or(Value::Array(vec![])),
                    );
                }
            }

            serde_json::to_writer_pretty(file, &result)?;
            Ok(())
        })();

        if let Err(e) = result {
            Task::done(Message::Response(Err(format!(
                "Failed to save track template: {}",
                e
            ))))
        } else {
            Task::done(Message::None)
        }
    }

    pub(in crate::gui) fn existing_peak_file_rel(clip: &Value) -> Option<String> {
        let rel = clip.get("peaks_file")?.as_str()?;
        let path = Path::new(rel);
        let mut components = path.components();
        if !matches!(
            components.next(),
            Some(std::path::Component::Normal(root)) if root == "peaks"
        ) || !matches!(components.next(), Some(std::path::Component::Normal(_)))
            || !components.all(|component| matches!(component, std::path::Component::Normal(_)))
        {
            return None;
        }
        Some(rel.to_string())
    }
}
