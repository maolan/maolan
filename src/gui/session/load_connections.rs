use super::*;

impl Maolan {
    pub(in crate::gui) fn restore_session_connections(
        &mut self,
        session: &Value,
        loaded_jack_routing: &Option<maolan_engine::message::JackGraphInfo>,
        session_root: &Path,
        restore_actions: &mut Vec<Action>,
        warnings: &mut Vec<String>,
    ) {
        let iodelay_enabled = session["iodelay"]["enabled"].as_bool().unwrap_or(false);
        restore_actions.push(Action::IoDelayConfigure {
            enabled: iodelay_enabled,
            gain: session["iodelay"]["gain"].as_f64().unwrap_or(1.0) as f32,
        });
        if iodelay_enabled {
            let gain = session["iodelay"]["gain"].as_f64().unwrap_or(1.0) as f32;
            let mut measurement_ids = session["iodelay"]["measurements"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|measurement| measurement["id"].as_u64())
                .collect::<Vec<_>>();
            if measurement_ids.is_empty()
                && session["iodelay"]["measurement_added"]
                    .as_bool()
                    .unwrap_or(false)
            {
                measurement_ids.push(0);
            }
            measurement_ids.sort_unstable();
            measurement_ids.dedup();
            restore_actions.extend(measurement_ids.into_iter().map(|measurement_id| {
                Action::IoDelayAddMeasurement {
                    measurement_id,
                    gain,
                }
            }));
        }
        if let Some(connections_value) = session.get("connections") {
            match serde_json::from_value::<Vec<Connection>>(connections_value.clone()) {
                Ok(saved_connections) => {
                    for conn in saved_connections {
                        if !iodelay_enabled
                            && (conn.from_track == crate::state::IO_DELAY_ID
                                || conn.from_track.starts_with("iodelay:measurement:")
                                || conn.to_track == crate::state::IO_DELAY_ID
                                || conn.to_track.starts_with("iodelay:measurement:"))
                        {
                            continue;
                        }
                        restore_actions.push(Action::Connect {
                            from_track: conn.from_track,
                            from_port: conn.from_port,
                            to_track: conn.to_track,
                            to_port: conn.to_port,
                            kind: conn.kind,
                        });
                    }
                }
                Err(e) => {
                    warnings.push(format!("Failed to parse 'connections': {e}"));
                }
            }
        }
        if let Some(jack_routing) = loaded_jack_routing.as_ref() {
            let restore_jack = {
                let state = self.state.read().expect("state lock poisoned");
                Self::should_restore_jack_routing(&state.selected_backend)
            };
            if restore_jack {
                for connection in &jack_routing.connections {
                    restore_actions.push(Action::JackConnect {
                        source: connection.source.clone(),
                        destination: connection.destination.clone(),
                    });
                }
            }
        }
        {
            #[cfg(target_os = "macos")]
            let au_plugins = {
                let state = self.state.read().expect("state lock poisoned");
                state.au_plugins.clone()
            };
            let (vst3_plugins, clap_plugins) = {
                let state = self.state.read().expect("state lock poisoned");
                (state.vst3_plugins.clone(), state.clap_plugins.clone())
            };
            let valid_track_names = session
                .get("tracks")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|track| track.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .collect::<std::collections::BTreeSet<_>>();
            let graphs = crate::session_restore::plugin_support::merged_session_graphs(session);
            if let Some(graphs) = graphs.as_object() {
                for (track_name, graph_v) in graphs {
                    if !valid_track_names.contains(track_name) {
                        tracing::warn!(
                            "Skipping plugin graph for unknown track '{}' (valid tracks: {:?})",
                            track_name,
                            valid_track_names
                        );
                        continue;
                    }
                    let has_plugin_payload =
                        crate::session_restore::plugin_support::graph_has_restore_payload(graph_v);
                    if !has_plugin_payload && !Self::graph_has_connectable_restore_payload(graph_v)
                    {
                        continue;
                    }
                    // Only a plugin payload replaces the track-level default
                    // passthrough; connectable-only graphs (folder inner
                    // connections, disabled defaults) replay on top of it.
                    if has_plugin_payload {
                        restore_actions.push(Action::TrackClearDefaultPassthrough {
                            track_name: track_name.clone(),
                        });
                    }
                    let Some(plugins_arr) = graph_v["plugins"].as_array() else {
                        continue;
                    };
                    let mut runtime_nodes = Vec::new();
                    let mut next_instance_id = 0usize;
                    for p in plugins_arr {
                        let Some(uri) = p["uri"].as_str() else {
                            continue;
                        };
                        match p.get("format").and_then(Value::as_str) {
                            Some("LV2") => {
                                #[cfg(unix)]
                                {
                                    let instance_id = next_instance_id;
                                    next_instance_id += 1;
                                    runtime_nodes.push(
                                        maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                            instance_id,
                                        ),
                                    );
                                    restore_actions.push(Action::TrackLoadLv2Plugin {
                                        track_name: track_name.clone(),
                                        plugin_uri: uri.to_string(),
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::lv2_state_from_json(&p["state"]) {
                                        restore_actions.push(Action::TrackSetLv2PluginState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    }
                                }
                            }
                            Some("VST3") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        instance_id,
                                    ),
                                );
                                if let Some(plugin_id) =
                                    Self::resolve_vst3_plugin_id(uri, &vst3_plugins)
                                {
                                    restore_actions.push(Action::TrackLoadVst3Plugin {
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                } else {
                                    warnings.push(format!(
                                        "VST3 plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
                                }
                            }
                            #[cfg(target_os = "macos")]
                            Some("AU") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        instance_id,
                                    ),
                                );
                                if let Some(plugin_id) =
                                    Self::resolve_au_plugin_id(uri, &au_plugins)
                                {
                                    restore_actions.push(Action::TrackLoadAuPlugin {
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::au_state_from_json(&p["state"]) {
                                        restore_actions.push(Action::TrackAuRestoreState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    }
                                } else {
                                    warnings.push(format!(
                                        "AU plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
                                }
                            }
                            Some("CLAP") => {
                                let instance_id = next_instance_id;
                                next_instance_id += 1;
                                runtime_nodes.push(
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        instance_id,
                                    ),
                                );
                                let resolved = Self::resolve_clap_plugin_id(uri, &clap_plugins);
                                if let Some(plugin_id) = resolved {
                                    restore_actions.push(Action::TrackLoadClapPlugin {
                                        track_name: track_name.clone(),
                                        plugin_id,
                                        instance_id: Some(instance_id),
                                    });
                                    if let Some(state) = Self::clap_state_from_json_resolved(
                                        &p["state"],
                                        session_root,
                                    ) {
                                        tracing::info!(%track_name, instance_id, state_len = state.bytes.len(), "load: restoring CLAP plugin state");
                                        restore_actions.push(Action::TrackClapRestoreState {
                                            track_name: track_name.clone(),
                                            instance_id,
                                            state,
                                        });
                                    } else {
                                        tracing::info!(%track_name, instance_id, "load: no CLAP plugin state to restore");
                                    }
                                } else {
                                    warnings.push(format!(
                                        "CLAP plugin '{}' not found in registry (track '{}')",
                                        uri, track_name
                                    ));
                                }
                            }
                            _ => {}
                        }
                    }

                    if let Some(connections_arr) = graph_v["connections"].as_array() {
                        for c in connections_arr {
                            let Some(from_node) = Self::plugin_node_from_json_with_runtime_nodes(
                                &c["from_node"],
                                &runtime_nodes,
                            ) else {
                                continue;
                            };
                            let Some(to_node) = Self::plugin_node_from_json_with_runtime_nodes(
                                &c["to_node"],
                                &runtime_nodes,
                            ) else {
                                continue;
                            };
                            let Some(kind) = Self::kind_from_json(&c["kind"]) else {
                                continue;
                            };
                            let from_port = c["from_port"].as_u64().unwrap_or(0) as usize;
                            let to_port = c["to_port"].as_u64().unwrap_or(0) as usize;
                            match kind {
                                Kind::Audio => {
                                    restore_actions.push(Action::TrackConnectPluginAudio {
                                        track_name: track_name.clone(),
                                        from_node,
                                        from_port,
                                        to_node,
                                        to_port,
                                    })
                                }
                                Kind::MIDI => {
                                    restore_actions.push(Action::TrackConnectPluginMidi {
                                        track_name: track_name.clone(),
                                        from_node,
                                        from_port,
                                        to_node,
                                        to_port,
                                    })
                                }
                            }
                        }
                    }

                    if let Some(positions) = graph_v["plugin_positions"].as_object() {
                        let index_to_id: std::collections::HashMap<usize, usize> =
                            runtime_nodes
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, node)| match node {
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        id,
                                    )
                                    | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(target_os = "macos")]
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(unix)]
                                    maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    _ => None,
                                })
                                .collect();
                        for (idx_str, pos_v) in positions {
                            if let (Some(idx), Some(x), Some(y)) = (
                                idx_str.parse::<usize>().ok(),
                                pos_v["x"].as_f64(),
                                pos_v["y"].as_f64(),
                            ) && let Some(&instance_id) = index_to_id.get(&idx)
                            {
                                self.state
                                    .write()
                                    .expect("state lock poisoned")
                                    .plugin_graph_plugin_positions
                                    .entry(track_name.clone())
                                    .or_default()
                                    .insert(instance_id, Point::new(x as f32, y as f32));
                            }
                        }
                    }

                    if let Some(connectable_arr) = graph_v["connectable_connections"].as_array() {
                        let index_to_id: std::collections::HashMap<usize, usize> =
                            runtime_nodes
                                .iter()
                                .enumerate()
                                .filter_map(|(idx, node)| match node {
                                    maolan_engine::message::PluginGraphNode::ClapPluginInstance(
                                        id,
                                    )
                                    | maolan_engine::message::PluginGraphNode::Vst3PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(target_os = "macos")]
                                    maolan_engine::message::PluginGraphNode::AuPluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    #[cfg(unix)]
                                    maolan_engine::message::PluginGraphNode::Lv2PluginInstance(
                                        id,
                                    ) => Some((idx, *id)),
                                    _ => None,
                                })
                                .collect();
                        for conn in Self::connectable_connections_from_json(
                            &Value::Array(connectable_arr.clone()),
                            &index_to_id,
                        ) {
                            match conn.kind {
                                Kind::Audio => restore_actions.push(Action::TrackConnectAudio {
                                    track_name: track_name.clone(),
                                    from: conn.from,
                                    from_port: conn.from_port,
                                    to: conn.to,
                                    to_port: conn.to_port,
                                }),
                                Kind::MIDI => restore_actions.push(Action::TrackConnectMidi {
                                    track_name: track_name.clone(),
                                    from: conn.from,
                                    from_port: conn.from_port,
                                    to: conn.to,
                                    to_port: conn.to_port,
                                }),
                            }
                        }
                    }

                    Self::apply_disabled_default_connections(track_name, graph_v, restore_actions);
                }
            }
        }
    }
}
