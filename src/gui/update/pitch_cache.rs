use super::*;

const BASIC_PITCH_CACHE_VERSION: u8 = 3;

impl Maolan {
    pub(in crate::gui) fn pitch_correction_cache_file_name(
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
        if detector == maolan_engine::message::PitchCorrectionDetector::BasicPitch {
            BASIC_PITCH_CACHE_VERSION.hash(&mut hasher);
        }
        format!("{:016x}.json", hasher.finish())
    }

    pub(in crate::gui) fn pitch_correction_cache_file_path(
        session_root: &std::path::Path,
        source_name: &str,
        source_offset: usize,
        source_length: usize,
        detector: maolan_engine::message::PitchCorrectionDetector,
    ) -> std::path::PathBuf {
        session_root
            .join("pitch")
            .join(Self::pitch_correction_cache_file_name(
                source_name,
                source_offset,
                source_length,
                detector,
            ))
    }

    pub(in crate::gui) fn source_modified_unix_nanos(path: &std::path::Path) -> io::Result<u128> {
        let modified = fs::metadata(path)?.modified()?;
        let duration = modified.duration_since(UNIX_EPOCH).map_err(|e| {
            io::Error::other(format!(
                "Failed to read modification time for '{}': {e}",
                path.display()
            ))
        })?;
        Ok(duration.as_nanos())
    }

    pub(in crate::gui) fn load_cached_pitch_correction(
        session_root: &std::path::Path,
        source_path: &std::path::Path,
        request: &ClipPitchCorrectionRequest,
    ) -> io::Result<Option<crate::state::PitchCorrectionData>> {
        let path = Self::pitch_correction_cache_file_path(
            session_root,
            &request.source_name,
            request.source_offset,
            request.source_length,
            request.detector,
        );
        let cache_file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let cache: CachedPitchCorrectionFile =
            serde_json::from_reader(cache_file).map_err(|e| {
                io::Error::other(format!(
                    "Failed to read pitch correction cache '{}': {e}",
                    path.display()
                ))
            })?;
        if cache.source_name != request.source_name
            || cache.source_offset != request.source_offset
            || cache.source_length != request.source_length
            || cache.detector != request.detector
        {
            return Ok(None);
        }

        if let Some(expected_modified_nanos) = cache.source_modified_unix_nanos {
            match Self::source_modified_unix_nanos(source_path) {
                Ok(current_modified_nanos) if current_modified_nanos == expected_modified_nanos => {
                }
                _ => return Ok(None),
            }
        }

        if cache.raw_points.is_empty() {
            return Ok(None);
        }

        let frame_likeness = request.frame_likeness.clamp(0.05, 2.0);
        let raw_points: Vec<crate::state::PitchCorrectionPoint> = cache
            .raw_points
            .into_iter()
            .map(|point| crate::state::PitchCorrectionPoint {
                layer_id: None,
                note_id: point.note_id,
                start_sample: point.start_sample,
                length_samples: point.length_samples,
                detected_midi_pitch: point.detected_midi_pitch,
                target_midi_pitch: point.target_midi_pitch,
                clarity: point.clarity,
            })
            .collect();

        let mut pitch_correction = crate::state::PitchCorrectionData {
            track_idx: request.track_idx.clone(),
            clip_index: request.clip_idx,
            clip_name: request.clip_name.clone(),
            clip_length_samples: request.source_length.max(1),
            frame_likeness,
            raw_points,
            points: Vec::new(),
        };
        Self::regroup_pitch_correction_frames(&mut pitch_correction, frame_likeness);

        Ok(Some(pitch_correction))
    }

    pub(in crate::gui) fn save_cached_pitch_correction(
        session_root: &std::path::Path,
        source_path: &std::path::Path,
        request: &ClipPitchCorrectionRequest,
        pitch_correction: &crate::state::PitchCorrectionData,
    ) -> io::Result<()> {
        fs::create_dir_all(session_root.join("pitch"))?;
        let path = Self::pitch_correction_cache_file_path(
            session_root,
            &request.source_name,
            request.source_offset,
            request.source_length,
            request.detector,
        );
        let source_modified_unix_nanos = Self::source_modified_unix_nanos(source_path).ok();
        let raw_points = pitch_correction
            .raw_points
            .iter()
            .map(|point| CachedPitchCorrectionPoint {
                note_id: point.note_id,
                start_sample: point.start_sample,
                length_samples: point.length_samples,
                detected_midi_pitch: point.detected_midi_pitch,
                target_midi_pitch: point.target_midi_pitch,
                clarity: point.clarity,
            })
            .collect();
        let cache = CachedPitchCorrectionFile {
            source_name: request.source_name.clone(),
            source_offset: request.source_offset,
            source_length: request.source_length,
            detector: request.detector,
            source_modified_unix_nanos,
            raw_points,
            clip_length_samples: pitch_correction.clip_length_samples,
            frame_likeness: pitch_correction.frame_likeness,
        };
        let file = fs::File::create(&path)?;
        serde_json::to_writer_pretty(file, &cache).map_err(|e| {
            io::Error::other(format!(
                "Failed to write pitch correction cache '{}': {e}",
                path.display()
            ))
        })
    }
}
