use super::*;
use maolan_widgets::iced::widget::column;

impl Maolan {
    pub(super) fn plugin_node_to_json(
        node: &maolan_engine::message::PluginGraphNode,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        use maolan_engine::message::PluginGraphNode;
        match node {
            PluginGraphNode::TrackInput => Some(json!({"type":"track_input"})),
            PluginGraphNode::TrackOutput => Some(json!({"type":"track_output"})),
            #[cfg(unix)]
            PluginGraphNode::Lv2PluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"plugin","plugin_index":idx})),
            PluginGraphNode::Vst3PluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"vst3_plugin","plugin_index":idx})),
            #[cfg(target_os = "macos")]
            PluginGraphNode::AuPluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"au_plugin","plugin_index":idx})),
            PluginGraphNode::ClapPluginInstance(id) => id_to_index
                .get(id)
                .copied()
                .map(|idx| json!({"type":"clap_plugin","plugin_index":idx})),
        }
    }

    #[allow(dead_code)]
    pub(super) fn plugin_node_from_json_with_runtime_nodes(
        v: &Value,
        runtime_nodes: &[maolan_engine::message::PluginGraphNode],
    ) -> Option<maolan_engine::message::PluginGraphNode> {
        use maolan_engine::message::PluginGraphNode;
        if let Some(node_name) = v.as_str() {
            return match node_name {
                "TrackInput" => Some(PluginGraphNode::TrackInput),
                "TrackOutput" => Some(PluginGraphNode::TrackOutput),
                _ => None,
            };
        }

        let t = v["type"].as_str()?;
        match t {
            "track_input" => Some(PluginGraphNode::TrackInput),
            "track_output" => Some(PluginGraphNode::TrackOutput),
            #[cfg(unix)]
            "plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::Lv2PluginInstance(_)).then(|| node.clone())
                }),
            #[cfg(not(unix))]
            "plugin" => None,
            "vst3_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::Vst3PluginInstance(_)).then(|| node.clone())
                }),
            #[cfg(target_os = "macos")]
            "au_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::AuPluginInstance(_)).then(|| node.clone())
                }),
            "clap_plugin" => runtime_nodes
                .get(v["plugin_index"].as_u64()? as usize)
                .and_then(|node| {
                    matches!(node, PluginGraphNode::ClapPluginInstance(_)).then(|| node.clone())
                }),
            _ => None,
        }
    }

    pub(super) fn connectable_ref_to_json(
        ref_: &ConnectableRef,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        match ref_ {
            ConnectableRef::TrackInput => Some(json!({"type": "track_input"})),
            ConnectableRef::TrackOutput => Some(json!({"type": "track_output"})),
            ConnectableRef::ChildTrack(name) => Some(json!({"type": "child_track", "name": name})),
            ConnectableRef::ClapPlugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "clap_plugin",
                    "plugin_index": idx,
                })
            }),
            ConnectableRef::Vst3Plugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "vst3_plugin",
                    "plugin_index": idx,
                })
            }),
            #[cfg(target_os = "macos")]
            ConnectableRef::AuPlugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "au_plugin",
                    "plugin_index": idx,
                })
            }),
            #[cfg(unix)]
            ConnectableRef::Lv2Plugin(id) => id_to_index.get(id).copied().map(|idx| {
                json!({
                    "type": "lv2_plugin",
                    "plugin_index": idx,
                })
            }),
        }
    }

    pub(super) fn connectable_ref_from_json(
        v: &Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> Option<ConnectableRef> {
        let t = v["type"].as_str()?;
        match t {
            "track_input" => Some(ConnectableRef::TrackInput),
            "track_output" => Some(ConnectableRef::TrackOutput),
            "child_track" => Some(ConnectableRef::ChildTrack(v["name"].as_str()?.to_string())),
            "clap_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::ClapPlugin)
            }
            "vst3_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::Vst3Plugin)
            }
            #[cfg(target_os = "macos")]
            "au_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id.get(&idx).copied().map(ConnectableRef::AuPlugin)
            }
            #[cfg(unix)]
            "lv2_plugin" => {
                let idx = v["plugin_index"].as_u64()? as usize;
                index_to_id
                    .get(&idx)
                    .copied()
                    .map(ConnectableRef::Lv2Plugin)
            }
            _ => None,
        }
    }

    pub(super) fn connectable_connection_to_json(
        conn: &ConnectableConnection,
        id_to_index: &std::collections::HashMap<usize, usize>,
    ) -> Option<Value> {
        let from = Self::connectable_ref_to_json(&conn.from, id_to_index)?;
        let to = Self::connectable_ref_to_json(&conn.to, id_to_index)?;
        Some(json!({
            "from": from,
            "from_port": conn.from_port,
            "to": to,
            "to_port": conn.to_port,
            "kind": Self::kind_to_json(conn.kind),
        }))
    }

    pub(super) fn connectable_connections_from_json(
        arr: &serde_json::Value,
        index_to_id: &std::collections::HashMap<usize, usize>,
    ) -> Vec<ConnectableConnection> {
        arr.as_array()
            .map(|connections| {
                connections
                    .iter()
                    .filter_map(|c| {
                        let from = Self::connectable_ref_from_json(&c["from"], index_to_id)?;
                        let to = Self::connectable_ref_from_json(&c["to"], index_to_id)?;
                        let kind = Self::kind_from_json(&c["kind"])?;
                        let from_port = c["from_port"].as_u64()? as usize;
                        let to_port = c["to_port"].as_u64()? as usize;
                        Some(ConnectableConnection {
                            from,
                            from_port,
                            to,
                            to_port,
                            kind,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn is_user_connectable_connection(conn: &ConnectableConnection) -> bool {
        let involves_child = matches!(conn.from, ConnectableRef::ChildTrack(_))
            || matches!(conn.to, ConnectableRef::ChildTrack(_));
        let involves_plugin = {
            let plugin = matches!(
                conn.from,
                ConnectableRef::ClapPlugin(_) | ConnectableRef::Vst3Plugin(_)
            ) || matches!(
                conn.to,
                ConnectableRef::ClapPlugin(_) | ConnectableRef::Vst3Plugin(_)
            );
            #[cfg(target_os = "macos")]
            let plugin = plugin
                || matches!(conn.from, ConnectableRef::AuPlugin(_))
                || matches!(conn.to, ConnectableRef::AuPlugin(_));
            #[cfg(unix)]
            {
                plugin
                    || matches!(conn.from, ConnectableRef::Lv2Plugin(_))
                    || matches!(conn.to, ConnectableRef::Lv2Plugin(_))
            }
            #[cfg(not(unix))]
            {
                plugin
            }
        };
        involves_child || involves_plugin
    }

    pub(super) fn plugin_graph_snapshot_to_json(
        previous_graph: Option<&Value>,
        plugins: &[maolan_engine::message::PluginGraphPlugin],
        connections: &[maolan_engine::message::PluginGraphConnection],
    ) -> Value {
        let id_to_index: std::collections::HashMap<usize, usize> = plugins
            .iter()
            .enumerate()
            .map(|(idx, plugin)| (plugin.instance_id, idx))
            .collect();
        let previous_plugin_states = previous_graph
            .and_then(|graph| graph.get("plugins"))
            .and_then(Value::as_array)
            .map(|plugins| {
                plugins
                    .iter()
                    .filter_map(|plugin| {
                        Some((
                            (
                                plugin.get("format")?.as_str()?.to_string(),
                                plugin.get("uri")?.as_str()?.to_string(),
                            ),
                            plugin.get("state").cloned().unwrap_or(Value::Null),
                        ))
                    })
                    .collect::<std::collections::HashMap<(String, String), Value>>()
            })
            .unwrap_or_default();
        let plugins_json = plugins
            .iter()
            .map(|plugin| {
                let state_json = plugin.state.clone().unwrap_or_else(|| {
                    previous_plugin_states
                        .get(&(plugin.format.clone(), plugin.uri.clone()))
                        .cloned()
                        .unwrap_or(Value::Null)
                });
                json!({
                    "format": plugin.format,
                    "uri": plugin.uri,
                    "state": state_json,
                    "bypassed": plugin.bypassed,
                })
            })
            .collect::<Vec<_>>();
        let connections_json = connections
            .iter()
            .filter_map(|connection| {
                let from_node = Self::plugin_node_to_json(&connection.from_node, &id_to_index)?;
                let to_node = Self::plugin_node_to_json(&connection.to_node, &id_to_index)?;
                Some(json!({
                    "from_node": from_node,
                    "from_port": connection.from_port,
                    "to_node": to_node,
                    "to_port": connection.to_port,
                    "kind": Self::kind_to_json(connection.kind),
                }))
            })
            .collect::<Vec<_>>();
        json!({
            "plugins": plugins_json,
            "connections": connections_json,
        })
    }

    #[cfg(all(test, unix))]
    pub(super) fn plugin_graph_saved_state_from_json<T: serde::de::DeserializeOwned>(
        graph: Option<&Value>,
        plugin_index: usize,
    ) -> Option<T> {
        let state = graph
            .and_then(|graph| graph.get("plugins"))
            .and_then(Value::as_array)
            .and_then(|plugins| plugins.get(plugin_index))
            .and_then(|plugin| plugin.get("state"))
            .cloned()?;
        serde_json::from_value(state).ok()
    }

    #[cfg(unix)]
    pub(super) fn plugin_graph_json_with_saved_plugin_state(
        graph: Option<&Value>,
        plugin_index: usize,
        state: Value,
    ) -> Option<Value> {
        let mut graph = graph?.clone();
        let plugins = graph.get_mut("plugins")?.as_array_mut()?;
        let plugin = plugins.get_mut(plugin_index)?;
        let plugin_object = plugin.as_object_mut()?;
        plugin_object.insert("state".to_string(), state);
        Some(graph)
    }
    #[cfg(not(unix))]
    pub(super) fn plugin_graph_json_with_saved_plugin_state(
        _graph: Option<&Value>,
        _plugin_index: usize,
        _state: Value,
    ) -> Option<Value> {
        None
    }

    #[cfg(unix)]
    #[allow(dead_code)]
    pub(super) fn plugin_graph_plugin_from_saved_json(
        instance_id: usize,
        plugin: &Value,
        lv2_plugins: &[maolan_engine::lv2::Lv2PluginInfo],
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
        #[cfg(target_os = "macos")] au_plugins: &[maolan_engine::au::AuPluginInfo],
        #[cfg(not(target_os = "macos"))] _au_plugins: &[()],
    ) -> Option<maolan_engine::message::PluginGraphPlugin> {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        let uri = plugin.get("uri").and_then(Value::as_str)?.to_string();
        match plugin.get("format").and_then(Value::as_str) {
            Some(format) if format.eq_ignore_ascii_case("LV2") => {
                let info = lv2_plugins.iter().find(|info| info.uri == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Lv2PluginInstance(instance_id),
                    instance_id,
                    format: "LV2".to_string(),
                    uri: uri.clone(),
                    plugin_id: uri.clone(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info.map(|info| info.midi_inputs).unwrap_or(0),
                    midi_outputs: info.map(|info| info.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("VST3") => {
                let info = vst3_plugins.iter().find(|info| info.path == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Vst3PluginInstance(instance_id),
                    instance_id,
                    format: "VST3".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info
                        .map(|info| usize::from(info.has_midi_input))
                        .unwrap_or(0),
                    midi_outputs: info
                        .map(|info| usize::from(info.has_midi_output))
                        .unwrap_or(0),
                    state: None,
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("CLAP") => {
                let info = clap_plugins
                    .iter()
                    .find(|info| info.path == uri)
                    .or_else(|| {
                        clap_plugins.iter().find(|info| {
                            info.path.split_once("::").is_some_and(|(_, id)| id == uri)
                        })
                    });
                let resolved_uri = info
                    .map(|info| info.path.clone())
                    .unwrap_or_else(|| uri.clone());
                let caps = info.and_then(|info| info.capabilities.as_ref());
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::ClapPluginInstance(instance_id),
                    instance_id,
                    format: "CLAP".to_string(),
                    uri: resolved_uri.clone(),
                    plugin_id: resolved_uri
                        .split_once("::")
                        .map(|(_, id)| id.to_string())
                        .unwrap_or_else(|| uri.clone()),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    main_audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    midi_inputs: caps.map(|caps| caps.midi_inputs).unwrap_or(0),
                    midi_outputs: caps.map(|caps| caps.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            #[cfg(target_os = "macos")]
            Some(format) if format.eq_ignore_ascii_case("AU") => {
                let info = au_plugins.iter().find(|info| info.id == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::AuPluginInstance(instance_id),
                    instance_id,
                    format: "AU".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: 0,
                    midi_outputs: 0,
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            _ => None,
        }
    }

    #[cfg(not(unix))]
    #[allow(dead_code)]
    pub(super) fn plugin_graph_plugin_from_saved_json(
        instance_id: usize,
        plugin: &Value,
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
    ) -> Option<maolan_engine::message::PluginGraphPlugin> {
        use maolan_engine::message::{PluginGraphNode, PluginGraphPlugin};

        let uri = plugin.get("uri").and_then(Value::as_str)?.to_string();
        match plugin.get("format").and_then(Value::as_str) {
            Some(format) if format.eq_ignore_ascii_case("LV2") => None,
            Some(format) if format.eq_ignore_ascii_case("VST3") => {
                let info = vst3_plugins.iter().find(|info| info.path == uri);
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::Vst3PluginInstance(instance_id),
                    instance_id,
                    format: "VST3".to_string(),
                    uri: uri.clone(),
                    plugin_id: info.map(|info| info.id.clone()).unwrap_or_default(),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    main_audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    audio_inputs: info.map(|info| info.audio_inputs).unwrap_or(0),
                    audio_outputs: info.map(|info| info.audio_outputs).unwrap_or(0),
                    midi_inputs: info
                        .map(|info| usize::from(info.has_midi_input))
                        .unwrap_or(0),
                    midi_outputs: info
                        .map(|info| usize::from(info.has_midi_output))
                        .unwrap_or(0),
                    state: None,
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            Some(format) if format.eq_ignore_ascii_case("CLAP") => {
                let info = clap_plugins
                    .iter()
                    .find(|info| info.path == uri)
                    .or_else(|| {
                        clap_plugins.iter().find(|info| {
                            info.path.split_once("::").is_some_and(|(_, id)| id == uri)
                        })
                    });
                let resolved_uri = info
                    .map(|info| info.path.clone())
                    .unwrap_or_else(|| uri.clone());
                let caps = info.and_then(|info| info.capabilities.as_ref());
                Some(PluginGraphPlugin {
                    node: PluginGraphNode::ClapPluginInstance(instance_id),
                    instance_id,
                    format: "CLAP".to_string(),
                    uri: resolved_uri.clone(),
                    plugin_id: resolved_uri
                        .split_once("::")
                        .map(|(_, id)| id.to_string())
                        .unwrap_or_else(|| uri.clone()),
                    name: info
                        .map(|info| info.name.clone())
                        .unwrap_or_else(|| uri.clone()),
                    main_audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    main_audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    audio_inputs: caps.map(|caps| caps.audio_inputs).unwrap_or(0),
                    audio_outputs: caps.map(|caps| caps.audio_outputs).unwrap_or(0),
                    midi_inputs: caps.map(|caps| caps.midi_inputs).unwrap_or(0),
                    midi_outputs: caps.map(|caps| caps.midi_outputs).unwrap_or(0),
                    state: plugin.get("state").cloned(),
                    bypassed: plugin
                        .get("bypassed")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            }
            _ => None,
        }
    }

    #[cfg(unix)]
    #[allow(dead_code)]
    pub(super) fn plugin_graph_snapshot_from_json(
        graph: Option<&Value>,
        lv2_plugins: &[maolan_engine::lv2::Lv2PluginInfo],
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
        #[cfg(target_os = "macos")] au_plugins: &[maolan_engine::au::AuPluginInfo],
        #[cfg(not(target_os = "macos"))] _au_plugins: &[()],
    ) -> maolan_engine::message::PluginGraphSnapshot {
        #[cfg(not(target_os = "macos"))]
        let au_plugins = _au_plugins;
        let Some(graph) = graph else {
            return (Vec::new(), Vec::new());
        };
        let mut plugins = Vec::new();
        let mut runtime_nodes = Vec::new();
        if let Some(plugin_values) = graph.get("plugins").and_then(Value::as_array) {
            for (idx, plugin) in plugin_values.iter().enumerate() {
                let Some(saved) = Self::plugin_graph_plugin_from_saved_json(
                    idx,
                    plugin,
                    lv2_plugins,
                    vst3_plugins,
                    clap_plugins,
                    au_plugins,
                ) else {
                    continue;
                };
                runtime_nodes.push(saved.node.clone());
                plugins.push(saved);
            }
        }

        let mut connections = Vec::new();
        if let Some(connection_values) = graph.get("connections").and_then(Value::as_array) {
            for connection in connection_values {
                let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["from_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["to_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(kind) = Self::kind_from_json(&connection["kind"]) else {
                    continue;
                };
                connections.push(maolan_engine::message::PluginGraphConnection {
                    from_node,
                    from_port: connection["from_port"].as_u64().unwrap_or(0) as usize,
                    to_node,
                    to_port: connection["to_port"].as_u64().unwrap_or(0) as usize,
                    kind,
                });
            }
        }

        (plugins, connections)
    }

    #[cfg(not(unix))]
    #[allow(dead_code)]
    pub(super) fn plugin_graph_snapshot_from_json(
        graph: Option<&Value>,
        vst3_plugins: &[maolan_engine::vst3::Vst3PluginInfo],
        clap_plugins: &[maolan_engine::clap::ClapPluginInfo],
    ) -> maolan_engine::message::PluginGraphSnapshot {
        let Some(graph) = graph else {
            return (Vec::new(), Vec::new());
        };
        let mut plugins = Vec::new();
        let mut runtime_nodes = Vec::new();
        if let Some(plugin_values) = graph.get("plugins").and_then(Value::as_array) {
            for (idx, plugin) in plugin_values.iter().enumerate() {
                let Some(saved) = Self::plugin_graph_plugin_from_saved_json(
                    idx,
                    plugin,
                    vst3_plugins,
                    clap_plugins,
                ) else {
                    continue;
                };
                runtime_nodes.push(saved.node.clone());
                plugins.push(saved);
            }
        }

        let mut connections = Vec::new();
        if let Some(connection_values) = graph.get("connections").and_then(Value::as_array) {
            for connection in connection_values {
                let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["from_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                    &connection["to_node"],
                    &runtime_nodes,
                ) else {
                    continue;
                };
                let Some(kind) = Self::kind_from_json(&connection["kind"]) else {
                    continue;
                };
                connections.push(maolan_engine::message::PluginGraphConnection {
                    from_node,
                    from_port: connection["from_port"].as_u64().unwrap_or(0) as usize,
                    to_node,
                    to_port: connection["to_port"].as_u64().unwrap_or(0) as usize,
                    kind,
                });
            }
        }

        (plugins, connections)
    }

    pub(super) fn kind_to_json(kind: Kind) -> Value {
        match kind {
            Kind::Audio => json!("audio"),
            Kind::MIDI => json!("midi"),
        }
    }

    #[allow(dead_code)]
    pub(super) fn kind_from_json(v: &Value) -> Option<Kind> {
        match v.as_str()? {
            "audio" | "Audio" => Some(Kind::Audio),
            "midi" | "MIDI" => Some(Kind::MIDI),
            _ => None,
        }
    }

    #[cfg(unix)]
    pub(super) fn lv2_state_to_json(state: &[u8]) -> Value {
        json!(state)
    }

    #[cfg(unix)]
    pub(super) fn lv2_state_from_json(v: &Value) -> Option<Vec<u8>> {
        v.as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_u64().map(|n| n as u8))
                    .collect::<Vec<_>>()
            })
            .filter(|bytes| !bytes.is_empty())
    }

    pub(super) fn clap_state_from_json(v: &Value) -> Option<maolan_engine::clap::ClapPluginState> {
        serde_json::from_value(v.clone()).ok()
    }

    #[cfg(target_os = "macos")]
    pub(super) fn au_state_from_json(v: &Value) -> Option<maolan_engine::au::AuPluginState> {
        if v.is_null() {
            return None;
        }
        serde_json::from_value(v.clone()).ok()
    }

    pub(super) fn clap_state_from_json_resolved(
        v: &Value,
        session_root: &Path,
    ) -> Option<maolan_engine::clap::ClapPluginState> {
        let resolved = Self::resolve_collected_plugin_state_paths(v, session_root);
        serde_json::from_value(resolved).ok()
    }

    pub(super) fn generic_plugin_parameter_value(
        &self,
        track_name: &str,
        clip_idx: Option<usize>,
        instance_id: usize,
        param: &PluginParameterInfo,
    ) -> f64 {
        let value = self
            .plugin_params
            .generic_plugin_param_values
            .get(&(
                track_name.to_string(),
                clip_idx,
                instance_id,
                param.param_id,
            ))
            .copied()
            .unwrap_or(param.default_value);
        if param.min.is_finite() && param.max.is_finite() && param.min < param.max {
            value.clamp(param.min, param.max)
        } else {
            value.clamp(0.0, 1.0)
        }
    }

    pub(super) fn generic_plugin_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let Some(Show::GenericPluginView {
            track_name,
            clip_idx,
            instance_id,
            format,
            plugin_id,
            name,
        }) = self.modal.clone()
        else {
            return container(text("No plugin selected"))
                .padding(20)
                .width(Length::Fill)
                .height(Length::Fill)
                .into();
        };

        let parameters = {
            let state = self.state.read().expect("state lock poisoned");
            if let Some(clip_idx) = clip_idx {
                state
                    .plugin_parameters_by_clip
                    .get(&(track_name.clone(), clip_idx))
                    .and_then(|cache| cache.get(&instance_id))
                    .cloned()
            } else {
                state
                    .plugin_parameters_by_track
                    .get(&track_name)
                    .and_then(|cache| cache.get(&instance_id))
                    .cloned()
            }
        };

        let body: maolan_widgets::iced::Element<'_, Message> = match parameters {
            None => column![text("Loading parameters...").size(13)]
                .spacing(8)
                .into(),
            Some(parameters) if parameters.is_empty() => column![
                text("No editable parameters").size(13),
                text("This plugin did not expose host parameters.").size(12),
            ]
            .spacing(8)
            .into(),
            Some(parameters) => {
                let mut rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();
                for param in &parameters {
                    let value = self.generic_plugin_parameter_value(
                        &track_name,
                        clip_idx,
                        instance_id,
                        param,
                    );
                    let (min, max) = if param.min.is_finite()
                        && param.max.is_finite()
                        && param.min < param.max
                    {
                        (param.min as f32, param.max as f32)
                    } else {
                        (0.0, 1.0)
                    };
                    let slider_track = track_name.clone();
                    let slider_format = format.clone();
                    let param_id = param.param_id;
                    let slider = horizontal_slider(min..=max, value as f32, move |value| {
                        Message::GenericPluginParameterChanged {
                            track_name: slider_track.clone(),
                            clip_idx,
                            instance_id,
                            format: slider_format.clone(),
                            param_id,
                            value: f64::from(value),
                        }
                    })
                    .width(Length::Fill)
                    .height(Length::Fixed(14.0));
                    rows.push(
                        row![
                            text(param.name.clone())
                                .size(12)
                                .width(Length::FillPortion(2)),
                            text(format!("{:.3}", value))
                                .size(12)
                                .width(Length::Fixed(72.0)),
                            slider,
                        ]
                        .spacing(10)
                        .width(Length::Fill)
                        .into(),
                    );
                }
                scrollable(column(rows).spacing(10))
                    .height(Length::Fill)
                    .into()
            }
        };

        let mut actions = row![
            button("Refresh").on_press(Message::OpenGenericPluginUi {
                track_name: track_name.clone(),
                clip_idx,
                instance_id,
                format: format.clone(),
                plugin_id: plugin_id.clone(),
            }),
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary),
        ]
        .spacing(10);

        if format.eq_ignore_ascii_case("CLAP") {
            actions = actions.push(button("Native UI").on_press(Message::ShowClapPluginUi {
                track_name: track_name.clone(),
                clip_idx,
                instance_id,
                plugin_id,
            }));
        } else if format.eq_ignore_ascii_case("LV2") {
            #[cfg(unix)]
            {
                actions = actions.push(button("Native UI").on_press(Message::OpenLv2PluginUi {
                    track_name: track_name.clone(),
                    clip_idx,
                    instance_id,
                }));
            }
        }

        container(
            column![
                column![
                    text(name).size(18),
                    text(if let Some(clip_idx) = clip_idx {
                        format!(
                            "{} instance {} on {} clip {}",
                            format, instance_id, track_name, clip_idx
                        )
                    } else {
                        format!("{} instance {} on {}", format, instance_id, track_name)
                    })
                    .size(12),
                ]
                .spacing(3)
                .width(Length::Fill),
                body,
                actions,
            ]
            .spacing(14),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}
