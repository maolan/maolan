use super::*;

impl Maolan {
    pub(super) fn collect_to_session(&mut self) -> Result<String, String> {
        if self.pending.collect_to_session_operation.is_some() {
            return Err("A plugin resource collection is already in progress".to_string());
        }
        let Some(session_root) = self.session_dir.clone() else {
            return Err("Collect requires an opened/saved session folder".to_string());
        };

        let data_dir = session_root.join("data");
        std::fs::create_dir_all(&data_dir)
            .map_err(|e| format!("Failed to create data directory: {e}"))?;
        let groove_count = crate::clip::groove::consolidate_grooves(&session_root)
            .map_err(|error| format!("Failed to collect groove templates: {error}"))?;

        let mut clap_refs: Vec<PluginInstanceRef> = Vec::new();
        let mut lv2_refs: Vec<PluginInstanceRef> = Vec::new();

        {
            let state = self.state.read().expect("state lock poisoned");
            for (track_name, (plugins, _connections)) in &state.plugin_graphs_by_track {
                for plugin in plugins {
                    let plugin_ref = PluginInstanceRef::Track {
                        track_name: track_name.clone(),
                        instance_id: plugin.instance_id,
                    };
                    if plugin.format.eq_ignore_ascii_case("CLAP") {
                        clap_refs.push(plugin_ref);
                    } else if plugin.format.eq_ignore_ascii_case("LV2") {
                        lv2_refs.push(plugin_ref);
                    }
                }
            }
            for track in &state.tracks {
                for (clip_idx, clip) in track.audio.clips.iter().enumerate() {
                    if let Some(graph) = clip.plugin_graph_json.as_ref()
                        && let Some(plugins) = graph.get("plugins").and_then(Value::as_array)
                    {
                        for plugin in plugins {
                            let format = plugin
                                .get("format")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let Some(instance_id) = plugin
                                .get("instance_id")
                                .and_then(Value::as_u64)
                                .map(|n| n as usize)
                            else {
                                continue;
                            };
                            let plugin_ref = PluginInstanceRef::Clip {
                                track_name: track.name.clone(),
                                clip_idx,
                                instance_id,
                            };
                            if format.eq_ignore_ascii_case("CLAP") {
                                clap_refs.push(plugin_ref);
                            } else if format.eq_ignore_ascii_case("LV2") {
                                lv2_refs.push(plugin_ref);
                            }
                        }
                    }
                }
            }
        }

        if clap_refs.is_empty() && lv2_refs.is_empty() {
            return if groove_count == 0 {
                Ok("No plugin resources or groove templates to collect".to_string())
            } else {
                Ok(format!(
                    "Collected {groove_count} groove template(s) into grooves/"
                ))
            };
        }

        let mut pending_clap_refs = HashSet::new();
        for plugin_ref in &clap_refs {
            pending_clap_refs.insert(plugin_ref.clone());
        }

        self.pending.collect_to_session_operation = Some(CollectToSessionOperation {
            session_root,
            data_dir: data_dir.clone(),
            pending_clap_refs,
            pending_state_refs: HashSet::new(),
            copied_files: HashMap::new(),
            groove_count,
            finish: CollectResourceFinish::SaveSession,
        });

        for plugin_ref in &lv2_refs {
            Self::send_resource_dir_action(plugin_ref, "LV2", &data_dir, true);
        }
        for plugin_ref in &clap_refs {
            Self::send_clap_collect_resources_action(plugin_ref, &data_dir);
        }

        Ok("Collecting plugin files...".to_string())
    }

    pub(super) fn send_resource_dir_action(
        plugin_ref: &PluginInstanceRef,
        format: &str,
        data_dir: &Path,
        shared: bool,
    ) {
        let action = Self::resource_dir_action(plugin_ref, format, data_dir, shared);
        tokio::spawn(async move {
            if let Err(err) = CLIENT.send(EngineMessage::Request(action)).await {
                eprintln!("failed to send plugin resource action to engine: {err}");
            }
        });
    }

    pub(super) fn resource_dir_action(
        plugin_ref: &PluginInstanceRef,
        format: &str,
        data_dir: &Path,
        shared: bool,
    ) -> Action {
        let directory = data_dir.to_string_lossy().to_string();
        match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackSetPluginResourceDir {
                track_name: track_name.clone(),
                instance_id: *instance_id,
                format: format.to_string(),
                directory,
                shared,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipSetPluginResourceDir {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
                format: format.to_string(),
                directory,
                shared,
            },
        }
    }

    pub(super) fn send_clap_collect_resources_action(
        plugin_ref: &PluginInstanceRef,
        data_dir: &Path,
    ) {
        let set_directory = Self::resource_dir_action(plugin_ref, "CLAP", data_dir, true);
        let action = match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackClapCollectResources {
                track_name: track_name.clone(),
                instance_id: *instance_id,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipClapCollectResources {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
            },
        };
        tokio::spawn(async move {
            // Queue both requests in order; separate tasks can collect before
            // the plugin has received its destination directory.
            if let Err(err) = CLIENT.send(EngineMessage::Request(set_directory)).await {
                eprintln!("failed to set CLAP resource directory: {err}");
                return;
            }
            if let Err(err) = CLIENT.send(EngineMessage::Request(action)).await {
                eprintln!("failed to send CLAP resource action to engine: {err}");
            }
        });
    }

    pub(super) fn handle_clap_resource_files_response(
        &mut self,
        plugin_ref: &PluginInstanceRef,
        files: &[(u32, String)],
    ) -> Task<Message> {
        tracing::info!(?plugin_ref, ?files, "Received CLAP resource files");
        let Some(op) = self.pending.collect_to_session_operation.as_mut() else {
            return Task::none();
        };
        if !op.pending_clap_refs.remove(plugin_ref) {
            return Task::none();
        }

        for (_index, rel) in files {
            if rel.is_empty() {
                continue;
            }
            let rel_path = Path::new(rel);
            if rel_path.is_absolute()
                || rel_path
                    .components()
                    .any(|c| matches!(c, Component::ParentDir))
            {
                tracing::warn!(?plugin_ref, %rel, "Ignoring unsafe CLAP resource path");
                continue;
            }
            // The plugin already copied the file into the resource directory
            // and updated itself; record the mapping so the saved session can
            // reference the portable data/ path.
            op.copied_files
                .insert(op.data_dir.join(rel), format!("data/{rel}"));
        }

        // Plugins without resources need no new snapshot (and may not
        // implement the CLAP state extension).
        if files.is_empty() {
            if op.pending_clap_refs.is_empty() && op.pending_state_refs.is_empty() {
                return self.finish_collect_to_session();
            }
            return Task::none();
        }

        // Collection updates the live plugin's paths. Refresh our saved state
        // before rewriting those paths or saving the session/template.
        op.pending_state_refs.insert(plugin_ref.clone());
        let action = match plugin_ref {
            PluginInstanceRef::Track {
                track_name,
                instance_id,
            } => Action::TrackClapSnapshotState {
                track_name: track_name.clone(),
                instance_id: *instance_id,
            },
            PluginInstanceRef::Clip {
                track_name,
                clip_idx,
                instance_id,
            } => Action::ClipClapSnapshotState {
                track_name: track_name.clone(),
                clip_idx: *clip_idx,
                instance_id: *instance_id,
            },
        };
        self.send(action)
    }

    pub(super) fn handle_collected_plugin_state(
        &mut self,
        plugin_ref: &PluginInstanceRef,
    ) -> Task<Message> {
        let Some(op) = self.pending.collect_to_session_operation.as_mut() else {
            return Task::none();
        };
        if op.pending_state_refs.remove(plugin_ref)
            && op.pending_clap_refs.is_empty()
            && op.pending_state_refs.is_empty()
        {
            return self.finish_collect_to_session();
        }
        Task::none()
    }

    pub(super) fn finish_collect_to_session(&mut self) -> Task<Message> {
        let Some(op) = self.pending.collect_to_session_operation.take() else {
            return Task::none();
        };

        let copied_count = op.copied_files.len();
        let mut message = if copied_count == 0 {
            "No external CLAP files needed collecting".to_string()
        } else {
            format!("Collected {copied_count} plugin file(s) into data/")
        };
        if op.groove_count > 0 {
            message.push_str(&format!(
                "; collected {} groove template(s) into grooves/",
                op.groove_count
            ));
        }

        if !op.copied_files.is_empty() {
            self.rewrite_collected_plugin_state_paths(&op.session_root, &op.copied_files);
        }

        match op.finish {
            CollectResourceFinish::SaveSession => {
                if let Some(path) = self.session_dir.as_ref()
                    && let Err(e) = self.save(path.to_string_lossy().to_string())
                {
                    self.state.write().expect("state lock poisoned").message =
                        format!("{message}; failed to save session: {e}");
                    return Task::none();
                }
                self.state.write().expect("state lock poisoned").message = message;
                Task::none()
            }
            CollectResourceFinish::SaveTrackTemplate { track_name, path } => {
                self.state.write().expect("state lock poisoned").message =
                    format!("Saving template for {track_name}...");
                self.save_track_as_template(&track_name, path)
            }
        }
    }

    pub(super) fn read_utf8_string_from_bytes(
        bytes: &[u8],
        start: usize,
    ) -> Option<(usize, String)> {
        let mut end = start;
        while end < bytes.len() {
            match std::str::from_utf8(&bytes[end..end + 1]) {
                Ok(_)
                    if bytes[end].is_ascii_graphic()
                        || bytes[end] == b' '
                        || bytes[end] == b'\\'
                        || bytes[end] == b'/'
                        || bytes[end] == b'.'
                        || bytes[end] == b'_'
                        || bytes[end] == b'-' => {}
                _ => break,
            }
            end += 1;
        }
        if end - start < 4 {
            return None;
        }
        let s = std::str::from_utf8(&bytes[start..end]).ok()?;
        Some((end, s.to_string()))
    }

    pub(super) fn rewrite_collected_plugin_state_paths(
        &mut self,
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) {
        let mut state = self.state.write().expect("state lock poisoned");
        for (plugins, _connections) in state.plugin_graphs_by_track.values_mut() {
            for plugin in plugins.iter_mut() {
                if let Some(ref mut plugin_state) = plugin.state {
                    *plugin_state =
                        Self::rewrite_plugin_state_paths(plugin_state, session_root, copied_files);
                }
            }
        }
        for track in state.tracks.iter_mut() {
            for clip in track.audio.clips.iter_mut() {
                if let Some(ref mut graph) = clip.plugin_graph_json
                    && let Some(plugins) = graph.get_mut("plugins").and_then(Value::as_array_mut)
                {
                    for plugin in plugins.iter_mut() {
                        if let Some(plugin_state) = plugin.get_mut("state") {
                            *plugin_state = Self::rewrite_plugin_state_paths(
                                plugin_state,
                                session_root,
                                copied_files,
                            );
                        }
                    }
                }
            }
        }
    }

    pub(super) fn rewrite_plugin_state_paths(
        state: &Value,
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) -> Value {
        match state {
            Value::String(s) => {
                let resolved = Self::resolve_session_external_path(session_root, s);
                if let Some(dst_rel) = copied_files.get(&resolved) {
                    Value::String(dst_rel.clone())
                } else {
                    state.clone()
                }
            }
            Value::Array(arr) => {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u8))
                    .collect();
                if !bytes.is_empty() {
                    let rewritten = Self::rewrite_bytes_paths(&bytes, session_root, copied_files);
                    if rewritten != bytes {
                        return Value::Array(
                            rewritten
                                .into_iter()
                                .map(|b| Value::Number(serde_json::Number::from(b)))
                                .collect(),
                        );
                    }
                }
                Value::Array(
                    arr.iter()
                        .map(|v| Self::rewrite_plugin_state_paths(v, session_root, copied_files))
                        .collect(),
                )
            }
            Value::Object(obj) => {
                let mut new_obj = serde_json::Map::new();
                for (k, v) in obj {
                    new_obj.insert(
                        k.clone(),
                        Self::rewrite_plugin_state_paths(v, session_root, copied_files),
                    );
                }
                Value::Object(new_obj)
            }
            _ => state.clone(),
        }
    }

    pub(super) fn map_json_state_bytes(
        bytes: &[u8],
        map: impl FnOnce(&Value) -> Value,
    ) -> Option<Vec<u8>> {
        let (prefix, value) = if let Ok(value) = serde_json::from_slice::<Value>(bytes) {
            (&bytes[..0], value)
        } else {
            // Modeler state has a version header followed by a JSON document.
            let start = bytes.iter().position(|byte| *byte == b'\n')? + 1;
            let value = serde_json::from_slice::<Value>(&bytes[start..]).ok()?;
            (&bytes[..start], value)
        };
        let mapped = map(&value);
        if mapped == value {
            return Some(bytes.to_vec());
        }
        let mut result = prefix.to_vec();
        result.extend(serde_json::to_vec(&mapped).ok()?);
        Some(result)
    }

    pub(super) fn rewrite_bytes_paths(
        bytes: &[u8],
        session_root: &Path,
        copied_files: &HashMap<PathBuf, String>,
    ) -> Vec<u8> {
        if let Some(mapped) = Self::map_json_state_bytes(bytes, |value| {
            Self::rewrite_plugin_state_paths(value, session_root, copied_files)
        }) {
            return mapped;
        }
        let mut result = bytes.to_vec();
        let mut offset = 0;
        while offset + 4 <= result.len() {
            if let Some((end, s)) = Self::read_utf8_string_from_bytes(&result, offset) {
                let resolved = Self::resolve_session_external_path(session_root, &s);
                if let Some(dst_rel) = copied_files.get(&resolved) {
                    let before = result.len();
                    result.splice(offset..end, dst_rel.bytes());
                    let after = result.len();
                    offset = end + after - before;
                    continue;
                }
                offset = end;
            } else {
                offset += 1;
            }
        }
        result
    }

    /// Resolves relative `data/<file>` paths inside plugin state to absolute
    /// paths so the plugin can load them after the session is opened.
    pub(super) fn resolve_collected_plugin_state_paths(
        state: &Value,
        session_root: &Path,
    ) -> Value {
        Self::resolve_plugin_state_paths_impl(state, session_root)
    }

    pub(super) fn resolve_plugin_state_paths_impl(value: &Value, session_root: &Path) -> Value {
        match value {
            Value::String(s) => {
                let resolved = Self::resolve_session_relative_path(session_root, s);
                Value::String(resolved.to_string_lossy().to_string())
            }
            Value::Array(arr) => {
                let bytes: Vec<u8> = arr
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as u8))
                    .collect();
                if !bytes.is_empty() {
                    let rewritten = Self::resolve_bytes_paths(&bytes, session_root);
                    if rewritten != bytes {
                        return Value::Array(
                            rewritten
                                .into_iter()
                                .map(|b| Value::Number(serde_json::Number::from(b)))
                                .collect(),
                        );
                    }
                }
                Value::Array(
                    arr.iter()
                        .map(|v| Self::resolve_plugin_state_paths_impl(v, session_root))
                        .collect(),
                )
            }
            Value::Object(obj) => {
                let mut new_obj = serde_json::Map::new();
                for (k, v) in obj {
                    new_obj.insert(
                        k.clone(),
                        Self::resolve_plugin_state_paths_impl(v, session_root),
                    );
                }
                Value::Object(new_obj)
            }
            _ => value.clone(),
        }
    }

    pub(super) fn resolve_bytes_paths(bytes: &[u8], session_root: &Path) -> Vec<u8> {
        if let Some(mapped) = Self::map_json_state_bytes(bytes, |value| {
            Self::resolve_plugin_state_paths_impl(value, session_root)
        }) {
            return mapped;
        }
        let mut result = bytes.to_vec();
        let mut offset = 0;
        while offset + 4 <= result.len() {
            if let Some((end, s)) = Self::read_utf8_string_from_bytes(&result, offset) {
                let resolved = Self::resolve_session_relative_path(session_root, &s);
                let resolved_str = resolved.to_string_lossy().to_string();
                if resolved_str != s {
                    let before = result.len();
                    result.splice(offset..end, resolved_str.bytes());
                    let after = result.len();
                    offset = end + after - before;
                    continue;
                }
                offset = end;
            } else {
                offset += 1;
            }
        }
        result
    }

    pub(super) fn resolve_session_relative_path(session_root: &Path, path: &str) -> PathBuf {
        let p = PathBuf::from(path);
        if p.is_absolute() {
            return p;
        }
        let mut components = p.components();
        if matches!(components.next(), Some(Component::Normal(c)) if c == "data")
            && components.next().is_some()
        {
            session_root.join(&p)
        } else {
            // Only rewrite explicit data/ paths; leave other relative strings
            // (e.g. plugin-specific state markers) untouched.
            p
        }
    }

    pub(super) fn resolve_session_external_path(session_root: &Path, path: &str) -> PathBuf {
        let p = PathBuf::from(path);
        if p.is_absolute() {
            p
        } else {
            session_root.join(&p)
        }
    }
}
