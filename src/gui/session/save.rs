use super::*;

impl Maolan {
    pub(in crate::gui) fn save(&self, path: String) -> std::io::Result<()> {
        let filename = format!("{}.json", self.session_branch);
        let session_root = PathBuf::from(path.clone());
        let mut p = session_root.clone();
        p.push(&filename);
        fs::create_dir_all(&path)?;
        fs::create_dir_all(session_root.join("plugins"))?;
        fs::create_dir_all(session_root.join("data"))?;
        fs::create_dir_all(session_root.join("audio"))?;
        fs::create_dir_all(session_root.join("midi"))?;
        fs::create_dir_all(session_root.join("grooves"))?;
        fs::create_dir_all(session_root.join("peaks"))?;
        fs::create_dir_all(session_root.join("pitch"))?;
        {
            let mut state = self.state.write().expect("state lock poisoned");
            for track in &mut state.tracks {
                for clip in &mut track.audio.clips {
                    clip.ensure_id();
                }
                for clip in &mut track.midi.clips {
                    clip.ensure_id();
                }
            }
            for clip in &mut state.unused_audio_clips {
                clip.ensure_id();
            }
            for clip in &mut state.unused_midi_clips {
                clip.ensure_id();
            }
        }
        let file = File::create(&p)?;
        let mut peak_file_updates = Vec::new();
        let state = self.state.read().expect("state lock poisoned");
        let tracks_width = match state.tracks_width {
            Length::Fixed(v) => v,
            _ => 200.0,
        };
        let mixer_height = match state.mixer_height {
            Length::Fixed(v) => v,
            _ => 300.0,
        };
        let mut tracks_json = serde_json::to_value(&state.tracks).map_err(io::Error::other)?;
        if let Some(tracks) = tracks_json.as_array_mut() {
            for (track_idx, track) in tracks.iter_mut().enumerate() {
                let track_name = track["name"].as_str().unwrap_or("").to_string();
                let state_track = state.tracks.get(track_idx);
                if let Some(audio_clips) = track
                    .get_mut("audio")
                    .and_then(|m| m.get_mut("clips"))
                    .and_then(Value::as_array_mut)
                {
                    for (clip_idx, clip) in audio_clips.iter_mut().enumerate() {
                        let clip_name = clip
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let existing_rel = Self::existing_peak_file_rel(clip);
                        let source_path = session_root.join(&clip_name);
                        if let Some(rel) = existing_rel.as_ref() {
                            let abs = session_root.join(rel);
                            if Self::peak_cache_is_fresh(&source_path, &clip_name, &abs) {
                                if let Err(err) = Self::read_peak_cache_metadata(&abs)
                                    && err.kind() == io::ErrorKind::NotFound
                                    && let Some(metadata) =
                                        Self::peak_cache_source_metadata(&source_path, &clip_name)
                                {
                                    Self::write_peak_cache_metadata(&abs, &metadata)?;
                                }
                                continue;
                            }
                        }

                        let cache_metadata =
                            Self::peak_cache_source_metadata(&source_path, &clip_name);
                        let mut peaks = state_track
                            .and_then(|t| t.audio.clips.get(clip_idx))
                            .map(|c| c.peaks.clone())
                            .unwrap_or_default();
                        if peaks.is_empty()
                            && source_path.exists()
                            && let Ok(computed) = Self::compute_audio_clip_peaks(&source_path)
                        {
                            peaks = computed;
                        }
                        if !peaks.is_empty() {
                            let rel = existing_rel.unwrap_or_else(|| {
                                Self::build_peak_file_rel(&track_name, clip_idx, &clip_name)
                            });
                            let abs = session_root.join(&rel);
                            if let Some(parent) = abs.parent() {
                                fs::create_dir_all(parent)?;
                            }
                            let peak_json = json!({
                                "version": 1,
                                "track": track_name,
                                "clip": clip_name,
                                "peaks": peaks.as_ref(),
                            });
                            let peak_file = File::create(&abs)?;
                            serde_json::to_writer_pretty(BufWriter::new(peak_file), &peak_json)?;
                            if let Some(metadata) = cache_metadata {
                                Self::write_peak_cache_metadata(&abs, &metadata)?;
                            }
                            clip["peaks_file"] = Value::String(rel.clone());
                            peak_file_updates.push((track_idx, clip_idx, Some(rel)));
                        } else if existing_rel.is_some() && source_path.is_file() {
                            clip["peaks_file"] = Value::Null;
                            peak_file_updates.push((track_idx, clip_idx, None));
                        }
                    }
                }
                let Some(midi_clips) = track
                    .get_mut("midi")
                    .and_then(|m| m.get_mut("clips"))
                    .and_then(Value::as_array_mut)
                else {
                    continue;
                };
                for clip in midi_clips {
                    let Some(name) = clip.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    let lower = name.to_ascii_lowercase();
                    if !(lower.ends_with(".mid") || lower.ends_with(".midi")) {
                        continue;
                    }
                    let src_path = {
                        let p = PathBuf::from(name);
                        if p.is_absolute() {
                            p
                        } else {
                            let in_session = session_root.join(&p);
                            if in_session.exists() { in_session } else { p }
                        }
                    };
                    let basename = Path::new(name)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("clip.mid");
                    let rel = format!("midi/{basename}");
                    let dst_path = session_root.join(&rel);
                    if src_path.exists()
                        && src_path.is_file()
                        && src_path != dst_path
                        && let Err(_err) = fs::copy(&src_path, &dst_path)
                    {}
                    clip["name"] = Value::String(rel);
                }
            }
        }
        let graphs = {
            let mut graphs = serde_json::Map::new();
            for (track_name, (plugins, connections)) in &state.plugin_graphs_by_track {
                let id_to_index: std::collections::HashMap<usize, usize> = plugins
                    .iter()
                    .enumerate()
                    .map(|(idx, p)| (p.instance_id, idx))
                    .collect();
                let plugins_json: Vec<Value> = plugins
                    .iter()
                    .map(|p| {
                        let state_json = p.state.clone().unwrap_or(Value::Null);
                        let has_state = !state_json.is_null();
                        tracing::info!(%track_name, instance_id = p.instance_id, format = %p.format, has_state, "save: writing plugin state");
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
                            .find(|t| &t.name == track_name)
                            .map(|folder| {
                                Self::disabled_default_connections_json(
                                    folder,
                                    &state.tracks,
                                    actual,
                                )
                            })
                    })
                    .unwrap_or_default();
                let plugin_positions: serde_json::Map<String, Value> = state
                    .plugin_graph_plugin_positions
                    .get(track_name)
                    .map(|positions| {
                        plugins
                            .iter()
                            .enumerate()
                            .filter_map(|(idx, p)| {
                                positions
                                    .get(&p.instance_id)
                                    .map(|pos| (idx.to_string(), json!({ "x": pos.x, "y": pos.y })))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let visible_controllers = Self::visible_controllers_to_json(
                    &state.plugin_graph_visible_controllers,
                    track_name,
                    &id_to_index,
                );
                graphs.insert(
                    track_name.clone(),
                    json!({
                        "plugins": plugins_json,
                        "connections": conns_json,
                        "connectable_connections": connectable_conns_json,
                        "disabled_default_connections": disabled_defaults_json,
                        "plugin_positions": plugin_positions,
                        "visible_controllers": visible_controllers,
                    }),
                );
            }
            Value::Object(graphs)
        };
        let metadata_year = state.session_year.trim().parse::<u64>().ok();
        let metadata_track_number = state.session_track_number.trim().parse::<u64>().ok();
        let export_hw_out_ports: Vec<usize> =
            self.transfer.export_hw_out_ports.iter().copied().collect();
        let jack_routing = Self::jack_routing_for_save(&state);
        let connections: Vec<Connection> = state
            .connections
            .iter()
            .filter(|conn| conn.from_track != conn.to_track)
            .cloned()
            .collect();
        let result = json!({
            "tracks": tracks_json,
            "unused_audio_clips": serde_json::to_value(&state.unused_audio_clips).unwrap_or(Value::Array(vec![])),
            "unused_midi_clips": serde_json::to_value(&state.unused_midi_clips).unwrap_or(Value::Array(vec![])),
            "modulators": &self.modulators,
            "iodelay": &state.iodelay_section,
            "connections": connections,
            "jack_routing": jack_routing,
            "graphs": graphs,
            "metadata": {
                "author": state.session_author.clone(),
                "album": state.session_album.clone(),
                "year": metadata_year,
                "track_number": metadata_track_number,
                "genre": state.session_genre.clone(),
                "scale_root": state.piano_scale_root.to_string(),
                "scale_mode": state.piano_scale.to_string(),
            },
            "transport": {
                "loop_range_samples": self.transport.loop_range_samples.map(|(start, end)| vec![start, end]),
                "session_range_samples": self.transport.session_range_samples.map(|(start, end)| vec![start, end]),
                "loop_enabled": self.transport.loop_enabled,
                "punch_range_samples": self.transport.punch_range_samples.map(|(start, end)| vec![start, end]),
                "punch_enabled": self.transport.punch_enabled,
                "metronome_enabled": self.transport.metronome_enabled,
                "sample_rate_hz": state.hw_sample_rate_hz,
                "period_frames": state.oss_period_frames,
                "hw_out_level": state.hw_out_level,
                "hw_out_balance": state.hw_out_balance,
                "tempo": state.tempo,
                "time_signature_num": state.time_signature_num,
                "time_signature_denom": state.time_signature_denom,
                "musical_key": state.musical_key.to_string(),
                "tempo_points": state
                    .tempo_points
                    .iter()
                    .map(|p| json!({ "sample": p.sample, "bpm": p.bpm }))
                    .collect::<Vec<_>>(),
                "time_signature_points": state
                    .time_signature_points
                    .iter()
                    .map(|p| {
                        json!({
                            "sample": p.sample,
                            "numerator": p.numerator,
                            "denominator": p.denominator
                        })
                    })
                    .collect::<Vec<_>>(),
            },
            "ui": {
                "tracks_width": tracks_width,
                "mixer_height": mixer_height,
                "zoom_visible_bars": self.ui.zoom_visible_bars,
                "snap_mode": self.timing.snap_mode,
                "midi_snap_mode": self.timing.midi_snap_mode,
            },
            "export": {
                "sample_rate_hz": self.transfer.export_sample_rate_hz,
                "format_wav": self.transfer.export_format_wav,
                "format_flac": self.transfer.export_format_flac,
                "format_mp3": self.transfer.export_format_mp3,
                "format_ogg": self.transfer.export_format_ogg,
                "bit_depth": Self::export_bit_depth_to_json(self.transfer.export_bit_depth),
                "dither": Self::export_dither_to_json(self.transfer.export_dither),
                "render_mode": Self::export_render_mode_to_json(self.transfer.export_render_mode),
                "hw_out_ports": export_hw_out_ports,
                "realtime_fallback": self.transfer.export_realtime_fallback,
                "normalize": self.transfer.export_normalize,
                "normalize_mode": Self::export_normalize_mode_to_json(self.transfer.export_normalize_mode),
                "normalize_dbfs_input": self.transfer.export_normalize_dbfs_input,
                "normalize_lufs_input": self.transfer.export_normalize_lufs_input,
                "normalize_dbtp_input": self.transfer.export_normalize_dbtp_input,
                "normalize_tp_limiter": self.transfer.export_normalize_tp_limiter,
                "master_limiter": self.transfer.export_master_limiter,
                "master_limiter_ceiling_input": self.transfer.export_master_limiter_ceiling_input,
            },
            "midi_learn_global": {
                "play_pause": state.global_midi_learn_play_pause,
                "stop": state.global_midi_learn_stop,
                "record_toggle": state.global_midi_learn_record_toggle,
            },
            "midi_learn_session": Self::session_midi_learn_json(&state),
            "session_matrix": state.session.clone(),
        });
        drop(state);
        if !peak_file_updates.is_empty() {
            let mut state = self.state.write().expect("state lock poisoned");
            for (track_idx, clip_idx, peaks_file) in peak_file_updates {
                if let Some(clip) = state
                    .tracks
                    .get_mut(track_idx)
                    .and_then(|track| track.audio.clips.get_mut(clip_idx))
                {
                    clip.peaks_file = peaks_file;
                }
            }
        }
        serde_json::to_writer_pretty(file, &result)?;
        let commit_dir = session_root
            .join(".maolan_commits")
            .join(&self.session_branch);
        fs::create_dir_all(&commit_dir)?;
        let commit_filename = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
        let commit_path = commit_dir.join(format!("{}.json", commit_filename));
        fs::copy(&p, &commit_path)?;
        Ok(())
    }
}
