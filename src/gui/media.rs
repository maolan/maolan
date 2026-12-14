use super::*;

impl Maolan {
    pub(super) fn write_wav_f32(
        path: &Path,
        samples: &[f32],
        channels: usize,
        sample_rate: u32,
    ) -> io::Result<()> {
        maolan_engine::audio_codec::encode_audio_to_file(
            path,
            samples,
            channels.max(1),
            sample_rate,
            AudioEncodeFormat::Wav(WavBitDepth::Float32),
            AudioDither::None,
        )
    }

    pub(super) fn file_extension_lower(path: &Path) -> Option<String> {
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.trim_matches('.').to_ascii_lowercase())
    }

    pub(super) fn normalize_session_media_rel(path: &str) -> Option<String> {
        let candidate = Path::new(path);
        if candidate.is_absolute() {
            return None;
        }

        let mut parts = Vec::new();
        for component in candidate.components() {
            match component {
                std::path::Component::Normal(part) => {
                    parts.push(part.to_string_lossy().to_string());
                }
                std::path::Component::CurDir => {}
                _ => return None,
            }
        }

        if parts.is_empty() {
            None
        } else {
            Some(parts.join("/"))
        }
    }

    pub(super) fn is_cleanup_target_rel(path: &str) -> bool {
        if path.starts_with("data/") {
            return true;
        }

        if path.starts_with("audio/") || path.starts_with("midi/") {
            let rel_path = Path::new(path);
            let Some(ext) = Self::file_extension_lower(rel_path) else {
                return false;
            };
            if matches!(ext.as_str(), "wav" | "mid" | "midi") {
                return true;
            }
            if path.starts_with("audio/") && ext == "txt" {
                let stem = rel_path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("");
                return stem.contains("_pitchmap");
            }
            return false;
        }

        let extension = Path::new(path).extension().and_then(|ext| ext.to_str());
        (path.starts_with("peaks/") && matches!(extension, Some("json" | "meta")))
            || (path.starts_with("pitch/") && extension == Some("json"))
    }

    pub(super) fn insert_referenced_session_media_path(
        referenced: &mut HashSet<String>,
        path: &str,
    ) {
        let Some(rel) = Self::normalize_session_media_rel(path) else {
            return;
        };
        if Self::is_cleanup_target_rel(&rel) {
            if rel.starts_with("peaks/")
                && Path::new(&rel).extension().and_then(|ext| ext.to_str()) == Some("json")
            {
                referenced.insert(format!("{rel}.meta"));
            }
            referenced.insert(rel);
        }
    }

    pub(super) fn pitch_correction_cache_rel(
        source_name: &str,
        source_offset: usize,
        source_length: usize,
        detector: maolan_engine::message::PitchCorrectionDetector,
    ) -> String {
        let mut hasher = DefaultHasher::new();
        source_name.hash(&mut hasher);
        source_offset.hash(&mut hasher);
        source_length.hash(&mut hasher);
        detector.hash(&mut hasher);
        format!("pitch/{:016x}.json", hasher.finish())
    }

    pub(super) fn insert_pitch_correction_cache_reference(
        referenced: &mut HashSet<String>,
        clip: &crate::state::AudioClip,
    ) {
        let Some(source_name) = clip.pitch_correction_source_name.as_deref() else {
            return;
        };
        let Some(source_rel) = Self::normalize_session_media_rel(source_name) else {
            return;
        };
        let cache_rel = Self::pitch_correction_cache_rel(
            &source_rel,
            clip.pitch_correction_source_offset.unwrap_or(clip.offset),
            clip.pitch_correction_source_length.unwrap_or(clip.length),
            clip.pitch_correction_detector,
        );
        referenced.insert(cache_rel);
    }

    pub(super) fn referenced_session_media_paths_from_tracks(
        tracks: &[crate::state::Track],
    ) -> HashSet<String> {
        let mut referenced = HashSet::new();

        for track in tracks {
            for clip in &track.audio.clips {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
                if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, source_name);
                }
                if let Some(peaks_file) = clip.peaks_file.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, peaks_file);
                }
                Self::insert_pitch_correction_cache_reference(&mut referenced, clip);
            }
            for clip in &track.midi.clips {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
            }
            for clip in &track.frozen_audio_backup {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
                if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, source_name);
                }
                if let Some(peaks_file) = clip.peaks_file.as_deref() {
                    Self::insert_referenced_session_media_path(&mut referenced, peaks_file);
                }
                Self::insert_pitch_correction_cache_reference(&mut referenced, clip);
            }
            for clip in &track.frozen_midi_backup {
                Self::insert_referenced_session_media_path(&mut referenced, &clip.name);
            }
            if let Some(render_clip) = track.frozen_render_clip.as_deref() {
                Self::insert_referenced_session_media_path(&mut referenced, render_clip);
            }
        }

        referenced
    }

    pub(super) fn insert_plugin_asset_paths(
        referenced: &mut HashSet<String>,
        value: &Value,
        session_root: &Path,
    ) {
        match value {
            Value::String(path) => {
                let path = Path::new(path);
                let relative = if path.is_absolute() {
                    let Ok(relative) = path.strip_prefix(session_root) else {
                        return;
                    };
                    relative.to_string_lossy().replace('\\', "/")
                } else {
                    path.to_string_lossy().replace('\\', "/")
                };
                if relative.starts_with("data/") {
                    Self::insert_referenced_session_media_path(referenced, &relative);
                }
            }
            Value::Array(values) => {
                let bytes: Option<Vec<u8>> = values
                    .iter()
                    .map(|value| value.as_u64().map(|byte| byte as u8))
                    .collect();
                if let Some(bytes) = bytes {
                    let payload = if bytes.starts_with(b"maolan-modeler-state-") {
                        bytes
                            .iter()
                            .position(|byte| *byte == b'\n')
                            .map(|newline| &bytes[newline + 1..])
                    } else {
                        Some(bytes.as_slice())
                    };
                    if let Some(payload) = payload
                        && let Ok(value) = serde_json::from_slice::<Value>(payload)
                    {
                        Self::insert_plugin_asset_paths(referenced, &value, session_root);
                    }
                } else {
                    for value in values {
                        Self::insert_plugin_asset_paths(referenced, value, session_root);
                    }
                }
            }
            Value::Object(values) => {
                for value in values.values() {
                    Self::insert_plugin_asset_paths(referenced, value, session_root);
                }
            }
            _ => {}
        }
    }

    pub(super) fn insert_plugin_asset_paths_from_tracks(
        referenced: &mut HashSet<String>,
        tracks: &[crate::state::Track],
        session_root: &Path,
    ) {
        for track in tracks {
            for clip in &track.audio.clips {
                if let Some(graph) = &clip.plugin_graph_json {
                    Self::insert_plugin_asset_paths(referenced, graph, session_root);
                }
            }
        }
    }

    pub(super) fn insert_referenced_unused_clip_paths(
        referenced: &mut HashSet<String>,
        audio_clips: &[crate::state::AudioClip],
        midi_clips: &[crate::state::MIDIClip],
    ) {
        for clip in audio_clips {
            Self::insert_referenced_session_media_path(referenced, &clip.name);
            if let Some(source_name) = clip.pitch_correction_source_name.as_deref() {
                Self::insert_referenced_session_media_path(referenced, source_name);
            }
            if let Some(peaks_file) = clip.peaks_file.as_deref() {
                Self::insert_referenced_session_media_path(referenced, peaks_file);
            }
            Self::insert_pitch_correction_cache_reference(referenced, clip);
        }
        for clip in midi_clips {
            Self::insert_referenced_session_media_path(referenced, &clip.name);
        }
    }

    #[cfg(test)]
    pub(super) fn referenced_session_media_paths(
        state: &crate::state::StateData,
    ) -> HashSet<String> {
        let mut referenced = Self::referenced_session_media_paths_from_tracks(&state.tracks);
        Self::insert_referenced_unused_clip_paths(
            &mut referenced,
            &state.unused_audio_clips,
            &state.unused_midi_clips,
        );
        referenced
    }

    pub(super) fn referenced_session_media_paths_from_file(
        path: &Path,
        session_root: &Path,
    ) -> io::Result<HashSet<String>> {
        #[derive(serde::Deserialize)]
        struct SessionFileTracks {
            #[serde(default)]
            tracks: Vec<crate::state::Track>,
            #[serde(default)]
            unused_audio_clips: Vec<crate::state::AudioClip>,
            #[serde(default)]
            unused_midi_clips: Vec<crate::state::MIDIClip>,
            #[serde(default)]
            session_matrix: Option<crate::state::SessionMatrix>,
            #[serde(default)]
            graphs: serde_json::Map<String, Value>,
        }

        let file = std::fs::File::open(path)?;
        let reader = std::io::BufReader::new(file);
        let session: SessionFileTracks = serde_json::from_reader(reader)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let mut referenced = Self::referenced_session_media_paths_from_tracks(&session.tracks);
        Self::insert_referenced_unused_clip_paths(
            &mut referenced,
            &session.unused_audio_clips,
            &session.unused_midi_clips,
        );
        Self::insert_plugin_asset_paths_from_tracks(&mut referenced, &session.tracks, session_root);
        for graph in session.graphs.values() {
            Self::insert_plugin_asset_paths(&mut referenced, graph, session_root);
        }

        // Session slots reference clips by id. Make sure media files for those
        // clips survive cleanup, even when the clip lives in the unused pool.
        if let Some(matrix) = session.session_matrix {
            let mut clip_id_to_name: std::collections::HashMap<&str, &str> =
                std::collections::HashMap::new();
            for track in &session.tracks {
                for clip in &track.audio.clips {
                    clip_id_to_name.insert(&clip.id, &clip.name);
                }
                for clip in &track.midi.clips {
                    clip_id_to_name.insert(&clip.id, &clip.name);
                }
            }
            for clip in &session.unused_audio_clips {
                clip_id_to_name.insert(&clip.id, &clip.name);
            }
            for clip in &session.unused_midi_clips {
                clip_id_to_name.insert(&clip.id, &clip.name);
            }
            for slot in matrix.slots.values().flat_map(|slots| slots.iter()) {
                if let Some(clip_ref) = &slot.clip
                    && let Some(name) = clip_id_to_name.get(clip_ref.clip_id.as_str())
                {
                    Self::insert_referenced_session_media_path(&mut referenced, name);
                }
            }
        }

        Ok(referenced)
    }

    pub(super) fn collect_cleanup_candidate_files(
        dir: &Path,
        session_root: &Path,
        referenced: &HashSet<String>,
        out: &mut Vec<(PathBuf, String)>,
    ) -> io::Result<()> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err),
        };

        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                Self::collect_cleanup_candidate_files(&path, session_root, referenced, out)?;
                continue;
            }
            if !file_type.is_file() {
                continue;
            }

            let Ok(rel_path) = path.strip_prefix(session_root) else {
                continue;
            };
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            if Self::is_cleanup_target_rel(&rel) && !referenced.contains(&rel) {
                out.push((path, rel));
            }
        }

        Ok(())
    }

    pub(super) fn delete_unused_session_media_files(
        &self,
        session_root: &Path,
    ) -> Result<SessionMediaCleanupReport, String> {
        let report = Self::delete_unused_session_media_files_for(
            &self.state,
            &self.session_branch,
            session_root,
        )?;
        if !report.deleted_clips.is_empty() {
            self.try_send_engine(EngineMessage::Request(Action::DeleteUnusedClips {
                clip_ids: report.deleted_clips.clone(),
            }));
        }
        Ok(report)
    }

    pub(super) fn delete_unused_session_media_files_for(
        state: &crate::state::State,
        session_branch: &str,
        session_root: &Path,
    ) -> Result<SessionMediaCleanupReport, String> {
        // Track-only references from the in-memory current branch.
        let mut referenced = {
            let state = state.read().expect("state lock poisoned");
            Self::referenced_session_media_paths_from_tracks(&state.tracks)
        };
        {
            let state = state.read().expect("state lock poisoned");
            Self::insert_plugin_asset_paths_from_tracks(
                &mut referenced,
                &state.tracks,
                session_root,
            );
            for (plugins, _) in state.plugin_graphs_by_track.values() {
                for plugin in plugins {
                    if let Some(plugin_state) = &plugin.state {
                        Self::insert_plugin_asset_paths(
                            &mut referenced,
                            plugin_state,
                            session_root,
                        );
                    }
                }
            }
        }

        // Other branch files contribute track and unused-pool references. The
        // current branch file is skipped: in-memory state is authoritative.
        let current_branch_file = format!("{session_branch}.json");
        if let Ok(entries) = std::fs::read_dir(session_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
                    continue;
                };
                if ext != "json" {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
                    && stem.starts_with('.')
                {
                    continue;
                }
                if path.file_name().and_then(|s| s.to_str()) == Some(current_branch_file.as_str()) {
                    continue;
                }
                match Self::referenced_session_media_paths_from_file(&path, session_root) {
                    Ok(refs) => referenced.extend(refs),
                    Err(_e) => {}
                }
            }
        }

        // Unused clips whose main media path is not referenced anywhere else
        // can be deleted completely. Clips still referenced by a live-view
        // session slot are in use and must survive.
        let mut deletable: Vec<String> = Vec::new();
        {
            let state = state.read().expect("state lock poisoned");
            let live_ids = state.session.slot_referenced_clip_ids();
            for clip in &state.unused_audio_clips {
                if live_ids.contains(&clip.id) {
                    continue;
                }
                if Self::normalize_session_media_rel(&clip.name)
                    .is_some_and(|rel| !referenced.contains(&rel))
                {
                    deletable.push(clip.id.clone());
                }
            }
            for clip in &state.unused_midi_clips {
                if live_ids.contains(&clip.id) {
                    continue;
                }
                if Self::normalize_session_media_rel(&clip.name)
                    .is_some_and(|rel| !referenced.contains(&rel))
                {
                    deletable.push(clip.id.clone());
                }
            }
        }

        let mut report = SessionMediaCleanupReport::default();
        if !deletable.is_empty() {
            {
                let mut state = state.write().expect("state lock poisoned");
                state
                    .unused_audio_clips
                    .retain(|clip| !deletable.contains(&clip.id));
                state
                    .unused_midi_clips
                    .retain(|clip| !deletable.contains(&clip.id));
            }
            report.deleted_clips = deletable;
        }

        // Surviving unused clips keep their media referenced.
        {
            let state = state.read().expect("state lock poisoned");
            Self::insert_referenced_unused_clip_paths(
                &mut referenced,
                &state.unused_audio_clips,
                &state.unused_midi_clips,
            );
        }

        let mut candidates = Vec::new();
        Self::collect_cleanup_candidate_files(
            &session_root.join("audio"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan audio/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("midi"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan midi/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("peaks"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan peaks/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("pitch"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan pitch/: {e}"))?;
        Self::collect_cleanup_candidate_files(
            &session_root.join("data"),
            session_root,
            &referenced,
            &mut candidates,
        )
        .map_err(|e| format!("Failed to scan data/: {e}"))?;
        candidates.sort_by(|a, b| a.1.cmp(&b.1));

        for (path, rel) in candidates {
            match fs::remove_file(&path) {
                Ok(()) => report.deleted_files.push(rel),
                Err(e) => report.failed_files.push(format!("{rel} ({e})")),
            }
        }

        Ok(report)
    }

    pub(super) fn is_import_audio_path(path: &Path) -> bool {
        matches!(
            Self::file_extension_lower(path).as_deref(),
            Some("wav" | "flac" | "mp3" | "ogg")
        )
    }

    pub(super) fn is_import_midi_path(path: &Path) -> bool {
        matches!(
            Self::file_extension_lower(path).as_deref(),
            Some("mid" | "midi")
        )
    }

    pub(super) fn import_track_base_name(path: &Path) -> String {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Track")
            .trim();
        let candidate = Self::sanitize_peak_file_component(stem);
        if candidate.is_empty() {
            "Track".to_string()
        } else {
            candidate
        }
    }

    pub(super) fn sanitize_generated_track_base_name(prompt: &str) -> String {
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return "Generated".to_string();
        }
        let shortened = prompt.chars().take(32).collect::<String>();
        let candidate = Self::sanitize_peak_file_component(&shortened);
        if candidate.is_empty() {
            "Generated".to_string()
        } else {
            candidate
        }
    }

    pub(super) fn generate_audio_tags_with_timing(
        tags: &str,
        bpm: f32,
        time_signature_num: u8,
        time_signature_denom: u8,
    ) -> String {
        let mut parts = tags
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        parts.push(format!("{:.0}bpm", bpm.clamp(MIN_TEMPO_BPM, MAX_TEMPO_BPM)));
        parts.push(format!(
            "{}/{} tempo signature",
            time_signature_num.max(1),
            time_signature_denom.max(1)
        ));
        parts.join(",")
    }

    pub(super) fn unique_track_name(base: &str, used_names: &mut HashSet<String>) -> String {
        if !used_names.contains(base) {
            let candidate = base.to_string();
            used_names.insert(candidate.clone());
            return candidate;
        }
        for n in 2..=9_999 {
            let candidate = format!("{base}_{n}");
            if !used_names.contains(&candidate) {
                used_names.insert(candidate.clone());
                return candidate;
            }
        }
        let fallback = format!("{base}_import");
        used_names.insert(fallback.clone());
        fallback
    }

    pub(super) fn unique_import_rel_path(
        session_root: &Path,
        subdir: &str,
        stem: &str,
        ext: &str,
    ) -> std::io::Result<String> {
        fs::create_dir_all(session_root.join(subdir))?;
        let clean_stem = Self::sanitize_peak_file_component(stem);
        let clean_ext = ext.trim_matches('.').to_ascii_lowercase();
        let mut index = 0usize;
        loop {
            let file_name = if index == 0 {
                format!("{clean_stem}.{clean_ext}")
            } else {
                format!("{clean_stem}_{index:03}.{clean_ext}")
            };
            let rel = format!("{subdir}/{file_name}");
            if !session_root.join(&rel).exists() {
                return Ok(rel);
            }
            index = index.saturating_add(1);
        }
    }
}
