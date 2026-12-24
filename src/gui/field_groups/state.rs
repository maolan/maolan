use crate::gui::*;

/// Transport, playback, loop/punch, record-arm, and step-recording state.
#[derive(Debug)]
pub struct TransportUiState {
    pub playing: bool,
    pub paused: bool,
    pub live_session_playing: bool,
    pub meter_stop_decay: Option<MeterStopDecay>,
    pub recorded_live_session_clip_passes: HashSet<(String, usize, String, usize, usize)>,
    pub live_session_record_start_sample: Option<usize>,
    pub metronome_enabled: bool,
    pub transport_samples: f64,
    pub last_playback_tick: Option<Instant>,
    pub pending_transport_position: Option<(Instant, usize)>,
    pub playback_rate_hz: f64,
    pub external_tempo_bpm: Option<f32>,
    pub timeline_scale_bpm: Option<f32>,
    pub timeline_scale_candidate: Option<(f32, Instant)>,
    pub loop_enabled: bool,
    pub loop_range_samples: Option<(usize, usize)>,
    pub session_range_samples: Option<(usize, usize)>,
    pub punch_enabled: bool,
    pub punch_range_samples: Option<(usize, usize)>,
    pub step_recording_active: bool,
    pub step_recording_cursor_samples: usize,
    pub record_armed: bool,
    pub pending_record_after_save: bool,
    pub midi_clip_previews: MidiClipPreviewMap,
}

impl Default for TransportUiState {
    fn default() -> Self {
        Self {
            playing: false,
            paused: false,
            live_session_playing: false,
            meter_stop_decay: None,
            recorded_live_session_clip_passes: HashSet::new(),
            live_session_record_start_sample: None,
            metronome_enabled: false,
            transport_samples: 0.0,
            last_playback_tick: None,
            pending_transport_position: None,
            playback_rate_hz: 48_000.0,
            external_tempo_bpm: None,
            timeline_scale_bpm: None,
            timeline_scale_candidate: None,
            loop_enabled: false,
            loop_range_samples: None,
            session_range_samples: None,
            punch_enabled: false,
            punch_range_samples: None,
            step_recording_active: false,
            step_recording_cursor_samples: 0,
            record_armed: false,
            pending_record_after_save: false,
            midi_clip_previews: HashMap::new(),
        }
    }
}

/// Active drag operations and clip snapping/hover state.
#[derive(Debug, Default)]
pub struct DragState {
    pub clip: Option<DraggedClip>,
    pub clip_preview_target_track: Option<String>,
    pub clip_preview_target_valid: bool,
    pub clip_preview_snap_adjust_samples: f32,
    pub clip_snap_targets: Vec<crate::state::ClipId>,
    pub dragging_session_slot: Option<(String, usize)>,
    pub dragging_session_clip: Option<crate::state::DraggedSessionClip>,
    pub dragging_pane_clip: Option<crate::state::DraggedSessionClip>,
    pub session_slot_record_target: Option<(String, usize)>,
}

/// Pending bookkeeping for save/import/export/freeze/peak and automation
/// plugin-add flows.
#[derive(Debug, Default)]
pub struct PendingOpsState {
    pub audition_sender: Option<tokio::sync::mpsc::UnboundedSender<Action>>,
    pub collect_to_session_operation: Option<CollectToSessionOperation>,
    pub pending_save_path: Option<String>,
    pub pending_save_tracks: std::collections::HashSet<String>,
    pub pending_save_clap_tracks: std::collections::HashSet<String>,
    pub pending_save_clap_clips: std::collections::HashSet<(String, usize, usize)>,
    pub pending_save_is_template: bool,
    pub pending_save_track_name: Option<String>,
    pub pending_peak_file_loads: HashMap<AudioClipKey, PathBuf>,
    pub pending_peak_rebuilds: HashSet<AudioClipKey>,
    pub pending_precomputed_peaks: HashMap<AudioClipKey, crate::state::ClipPeaks>,
    pub pending_source_lengths: HashMap<AudioClipKey, usize>,
    pub undo_peaks_cache: HashMap<AudioClipKey, crate::state::ClipPeaks>,
    pub undo_source_lengths_cache: HashMap<AudioClipKey, usize>,
    pub pending_track_freeze_restore: HashMap<String, TrackFreezeRestore>,
    pub pending_track_midi_editor_view_mode: HashMap<String, crate::message::MidiEditorViewMode>,
    pub pending_track_freeze_bounce: HashMap<String, PendingTrackFreezeBounce>,
    #[cfg(unix)]
    pub pending_add_lv2_automation_uris: HashSet<(String, String)>,
    #[cfg(unix)]
    pub pending_add_lv2_automation_instances: HashSet<(String, usize)>,
    pub pending_add_vst3_automation_paths: HashSet<(String, String)>,
    pub pending_add_vst3_automation_instances: HashSet<(String, usize)>,
    #[cfg(target_os = "macos")]
    pub pending_add_au_automation_paths: HashSet<(String, String)>,
    #[cfg(target_os = "macos")]
    pub pending_add_au_automation_instances: HashSet<(String, usize)>,
    pub pending_add_clap_automation_paths: HashSet<(String, String)>,
    pub pending_add_clap_automation_instances: HashSet<(String, usize)>,
    pub pending_midi_clip_previews: HashSet<(String, usize, String)>,
    pub freeze_in_progress: bool,
    pub freeze_progress: f32,
    pub freeze_track_name: Option<String>,
    pub freeze_cancel_requested: bool,
    pub pending_native_ui_fallback: Option<PendingNativeUiFallback>,
}

/// Automation touch/latch runtime overrides.
#[derive(Debug, Default)]
pub struct AutomationRuntimeState {
    pub track_automation_runtime: HashMap<String, TrackAutomationRuntime>,
    pub touch_automation_overrides:
        HashMap<String, HashMap<AutomationWriteKey, TouchAutomationOverride>>,
    pub touch_active_keys: HashMap<String, HashSet<AutomationWriteKey>>,
    pub latch_automation_overrides: HashMap<String, HashMap<AutomationWriteKey, f32>>,
}

/// Plugin scanner selection/filter state.
#[derive(Debug, Default)]
pub struct PluginScanState {
    #[cfg(unix)]
    pub selected_lv2_plugins: BTreeSet<String>,
    pub selected_vst3_plugins: BTreeSet<String>,
    #[cfg(target_os = "macos")]
    pub selected_au_plugins: BTreeSet<String>,
    pub selected_clap_plugins: BTreeSet<String>,
    pub plugin_list_filter: String,
}

/// Terminal state of the single multi-stem offline bounce job. The engine
/// renders every stem in one pass; the response handler records the outcome
/// here and wakes the export task, which consumes it after the notify.
#[derive(Debug, Default)]
pub enum StemBounceOutcome {
    #[default]
    Pending,
    Done(Vec<maolan_engine::message::OfflineBounceStem>),
    Canceled,
    Failed(String),
}

/// Import/export progress and format settings.
#[derive(Debug)]
pub struct TransferState {
    pub import_in_progress: bool,
    pub import_current_file: usize,
    pub import_total_files: usize,
    pub import_file_progress: f32,
    pub import_current_filename: String,
    pub import_current_operation: Option<String>,
    pub export_in_progress: bool,
    pub export_cancel: Arc<AtomicBool>,
    pub export_pending_bounces: HashSet<String>,
    pub export_bounce_notify: Option<Arc<tokio::sync::Notify>>,
    /// Terminal report of the single multi-stem bounce job: the response
    /// handler stores it, the export task picks it up after the notify.
    pub export_stem_bounce_outcome: Arc<std::sync::Mutex<StemBounceOutcome>>,
    /// While an export runs, the playhead mirrors the render position:
    /// the export's sample range
    /// and the transport position to restore when the export finishes.
    pub export_playhead_range: Option<(usize, usize)>,
    pub export_resume_sample: Option<f64>,
    pub export_progress: f32,
    pub export_operation: Option<String>,
    pub export_sample_rate_hz: u32,
    pub export_format_wav: bool,
    pub export_format_flac: bool,
    pub export_format_mp3: bool,
    pub export_format_ogg: bool,
    pub export_bit_depth: ExportBitDepth,
    pub export_dither: ExportDither,
    pub export_render_mode: ExportRenderMode,
    pub export_range: ExportRange,
    pub export_hw_out_ports: BTreeSet<usize>,
    pub export_stem_track_selection: BTreeSet<String>,
    pub export_realtime_fallback: bool,
    pub export_normalize: bool,
    pub export_normalize_mode: ExportNormalizeMode,
    pub export_normalize_dbfs_input: String,
    pub export_normalize_lufs_input: String,
    pub export_normalize_dbtp_input: String,
    pub export_normalize_tp_limiter: bool,
    pub export_master_limiter: bool,
    pub export_master_limiter_ceiling_input: String,
}

impl Default for TransferState {
    fn default() -> Self {
        Self {
            import_in_progress: false,
            import_current_file: 0,
            import_total_files: 0,
            import_file_progress: 0.0,
            import_current_filename: String::new(),
            import_current_operation: None,
            export_in_progress: false,
            export_cancel: Arc::new(AtomicBool::new(false)),
            export_pending_bounces: HashSet::new(),
            export_bounce_notify: None,
            export_stem_bounce_outcome: Arc::new(std::sync::Mutex::new(StemBounceOutcome::Pending)),
            export_playhead_range: None,
            export_resume_sample: None,
            export_progress: 0.0,
            export_operation: None,
            export_sample_rate_hz: 48_000,
            export_format_wav: true,
            export_format_flac: false,
            export_format_mp3: false,
            export_format_ogg: false,
            export_bit_depth: ExportBitDepth::Int24,
            export_dither: ExportDither::Triangular,
            export_render_mode: ExportRenderMode::Mixdown,
            export_range: ExportRange::Session,
            export_hw_out_ports: [0_usize, 1].into_iter().collect(),
            export_stem_track_selection: BTreeSet::new(),
            export_realtime_fallback: false,
            export_normalize: false,
            export_normalize_mode: ExportNormalizeMode::Peak,
            export_normalize_dbfs_input: "0.0".to_string(),
            export_normalize_lufs_input: "-23.0".to_string(),
            export_normalize_dbtp_input: "-1.0".to_string(),
            export_normalize_tp_limiter: true,
            export_master_limiter: true,
            export_master_limiter_ceiling_input: "-1.0".to_string(),
        }
    }
}

/// AI audio/MIDI generation and pitch-correction progress state.
#[derive(Debug)]
pub struct GenerateState {
    pub generate_audio_model: GenerateAudioModelOption,
    pub generate_audio_acestep_lm: GenerateAudioAceStepLmOption,
    pub generate_audio_prompt_editor: text_editor::Content,
    pub generate_audio_tags_input: String,
    pub generate_audio_backend: BurnBackendOption,
    pub generate_audio_key_root: NoteName,
    pub generate_audio_key_mode: KeyMode,
    pub generate_audio_cfg_scale_input: String,
    pub generate_audio_steps_input: usize,
    pub generate_audio_seconds_total_input: usize,
    pub generate_audio_in_progress: bool,
    pub generate_audio_progress: f32,
    pub generate_audio_operation: Option<String>,
    pub generate_audio_abort_handle: Option<tokio::task::AbortHandle>,
    #[cfg(unix)]
    pub generate_audio_process_id: Option<u32>,
    pub generate_midi_model: GenerateMidiModelOption,
    pub generate_midi_prompt_editor: text_editor::Content,
    pub generate_midi_backend: BurnBackendOption,
    pub generate_midi_key_root: NoteName,
    pub generate_midi_key_mode: KeyMode,
    pub generate_midi_bpm_input: String,
    pub generate_midi_time_signature_num_input: String,
    pub generate_midi_time_signature_denom_input: String,
    pub generate_midi_length_seconds_input: String,
    pub generate_midi_max_tokens_input: String,
    pub generate_midi_top_p_input: String,
    pub generate_midi_seed_input: String,
    pub generate_midi_in_progress: bool,
    pub generate_midi_progress: f32,
    pub generate_midi_operation: Option<String>,
    pub generate_midi_abort_handle: Option<tokio::task::AbortHandle>,
    #[cfg(unix)]
    pub generate_midi_process_id: Option<u32>,
    pub clip_pitch_correction_in_progress: bool,
    pub clip_pitch_correction_progress: f32,
    pub clip_pitch_correction_clip_name: String,
    pub clip_pitch_correction_operation: Option<String>,
    pub vespa_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub resynth_render_in_progress: bool,
    pub clip_vocal_in_progress: bool,
    pub clip_vocal_progress: f32,
    pub clip_vocal_clip_name: String,
    pub clip_vocal_operation: Option<String>,
    pub clip_vocal_abort_handle: Option<tokio::task::AbortHandle>,
    #[cfg(unix)]
    pub clip_vocal_process_id: Option<u32>,
}

impl Default for GenerateState {
    fn default() -> Self {
        Self {
            generate_audio_model: GenerateAudioModelOption::HappyNewYear,
            generate_audio_acestep_lm: GenerateAudioAceStepLmOption::default(),
            generate_audio_prompt_editor: text_editor::Content::new(),
            generate_audio_tags_input: String::new(),
            generate_audio_backend: BurnBackendOption::Vulkan,
            generate_audio_key_root: NoteName::C,
            generate_audio_key_mode: KeyMode::Major,
            generate_audio_cfg_scale_input: maolan_generate::DEFAULT_CFG_SCALE.to_string(),
            generate_audio_steps_input: 10,
            generate_audio_seconds_total_input: 180_usize,
            generate_audio_in_progress: false,
            generate_audio_progress: 0.0,
            generate_audio_operation: None,
            generate_audio_abort_handle: None,
            #[cfg(unix)]
            generate_audio_process_id: None,
            generate_midi_model: GenerateMidiModelOption::TextToMidi,
            generate_midi_prompt_editor: text_editor::Content::new(),
            generate_midi_backend: BurnBackendOption::Vulkan,
            generate_midi_key_root: NoteName::C,
            generate_midi_key_mode: KeyMode::Major,
            generate_midi_bpm_input: "120".to_string(),
            generate_midi_time_signature_num_input: "4".to_string(),
            generate_midi_time_signature_denom_input: "4".to_string(),
            generate_midi_length_seconds_input: "10".to_string(),
            generate_midi_max_tokens_input: "1024".to_string(),
            generate_midi_top_p_input: "0.98".to_string(),
            generate_midi_seed_input: "0".to_string(),
            generate_midi_in_progress: false,
            generate_midi_progress: 0.0,
            generate_midi_operation: None,
            generate_midi_abort_handle: None,
            #[cfg(unix)]
            generate_midi_process_id: None,
            clip_pitch_correction_in_progress: false,
            clip_pitch_correction_progress: 0.0,
            clip_pitch_correction_clip_name: String::new(),
            clip_pitch_correction_operation: None,
            vespa_cancel: None,
            resynth_render_in_progress: false,
            clip_vocal_in_progress: false,
            clip_vocal_progress: 0.0,
            clip_vocal_clip_name: String::new(),
            clip_vocal_operation: None,
            clip_vocal_abort_handle: None,
            #[cfg(unix)]
            clip_vocal_process_id: None,
        }
    }
}

/// Pane visibility, scroll/zoom, and misc layout flags.
#[derive(Debug)]
pub struct UiState {
    pub zoom_visible_bars: f32,
    pub editor_scroll_origin_samples: f32,
    pub editor_scroll_x: f32,
    pub editor_scroll_y: f32,
    pub mixer_scroll_x: f32,
    pub tracks_resize_hovered: bool,
    pub tracks_filter: String,
    pub mixer_resize_hovered: bool,
    pub tracks_visible: bool,
    pub editor_visible: bool,
    pub mixer_visible: bool,
    pub toolbar_visible: bool,
    pub show_log_window: bool,
    pub shortcuts_pane_visible: bool,
    pub shortcut_capture_action: Option<ShortcutAction>,
    pub modulators_pane_visible: bool,
    pub clips_pane_visible: bool,
    pub midi_mappings_panel_open: bool,
    pub midi_mappings_report_lines: Vec<String>,
    pub log_viewer_content: text_editor::Content,
    pub log_viewer_highlights: LogHighlightSettings,
    /// Cached filtered track-name list for the track-picker; rebuilt only when
    /// the names in state no longer match.
    /// Last status message shown in the status bar; re-cloned from state only
    /// when the message changed.
    pub status_message_cache: std::cell::RefCell<String>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            zoom_visible_bars: 127.0,
            editor_scroll_origin_samples: 0.0,
            editor_scroll_x: 0.0,
            editor_scroll_y: 0.0,
            mixer_scroll_x: 0.0,
            tracks_resize_hovered: false,
            tracks_filter: String::new(),
            mixer_resize_hovered: false,
            tracks_visible: true,
            editor_visible: true,
            mixer_visible: true,
            toolbar_visible: true,
            show_log_window: false,
            shortcuts_pane_visible: false,
            shortcut_capture_action: None,
            modulators_pane_visible: false,
            clips_pane_visible: false,
            midi_mappings_panel_open: false,
            midi_mappings_report_lines: Vec::new(),
            log_viewer_content: text_editor::Content::with_text(
                "[INFO] Thank you for using Maolan!",
            ),
            log_viewer_highlights: LogHighlightSettings::default(),
            status_message_cache: std::cell::RefCell::new(String::new()),
        }
    }
}

/// In-progress recording preview overlay state.
#[derive(Debug, Default)]
pub struct RecordingPreviewState {
    pub recording_preview_start_sample: Option<usize>,
    pub recording_preview_sample: Option<usize>,
    pub recording_preview_peaks: HashMap<String, maolan_engine::message::RecordingPeakPreview>,
}

/// Tempo/time-signature inputs, selection, and snap modes.
#[derive(Debug)]
pub struct TimingState {
    pub tempo_input: String,
    pub time_signature_num_input: String,
    pub time_signature_denom_input: String,
    pub tap_tempo_times: Vec<Instant>,
    pub last_sent_tempo_bpm: Option<f64>,
    pub last_sent_time_signature: Option<(u16, u16)>,
    pub selected_tempo_points: BTreeSet<usize>,
    pub selected_time_signature_points: BTreeSet<usize>,
    pub timing_selection_lane: Option<TimingSelectionLane>,
    pub snap_mode: SnapMode,
    pub midi_snap_mode: SnapMode,
}

impl Default for TimingState {
    fn default() -> Self {
        Self {
            tempo_input: "120".to_string(),
            time_signature_num_input: "4".to_string(),
            time_signature_denom_input: "4".to_string(),
            tap_tempo_times: Vec::new(),
            last_sent_tempo_bpm: Some(120.0),
            last_sent_time_signature: Some((4, 4)),
            selected_tempo_points: BTreeSet::new(),
            selected_time_signature_points: BTreeSet::new(),
            timing_selection_lane: None,
            snap_mode: SnapMode::default(),
            midi_snap_mode: SnapMode::default(),
        }
    }
}

/// Session open/save/autosave bookkeeping flags.
#[derive(Debug, Default)]
pub struct SessionOpsState {
    pub has_unsaved_changes: bool,
    pub engine_dirty: bool,
    pub pending_exit_after_save: bool,
    pub session_restore_in_progress: bool,
    pub last_autosave_snapshot: Option<Instant>,
    pub pending_recovery_session_dir: Option<PathBuf>,
    pub pending_autosave_recovery: Option<PendingAutosaveRecovery>,
    pub pending_open_session_dir: Option<PathBuf>,
    pub pending_branch_input: String,
}

/// Cached plugin parameter values for CLAP and generic plugins.
#[derive(Debug, Default)]
pub struct PluginParamState {
    pub clap_param_values: HashMap<(String, Option<usize>, usize, u32), f64>,
    pub generic_plugin_param_values: HashMap<(String, Option<usize>, usize, u32), f64>,
}
