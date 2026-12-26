use super::*;
use maolan_widgets::iced::widget::text_editor;

impl Maolan {
    pub(super) fn handle_show_message(&mut self, show: &Show) -> Task<Message> {
        if !self.state.read().expect("state lock poisoned").hw_loaded
            && matches!(
                show,
                Show::Save | Show::SaveAs | Show::SaveTemplateAs | Show::Open
            )
        {
            return Task::none();
        }
        self.state
            .write()
            .expect("state lock poisoned")
            .clear_modifiers();
        match show {
            Show::Save => {
                if let Some(path) = &self.session_dir {
                    return self.refresh_graphs_then_save(path.to_string_lossy().to_string());
                }
                Task::perform(
                    async {
                        AsyncFileDialog::new()
                            .set_title("Select folder to save session")
                            .set_directory("/tmp")
                            .pick_folder()
                            .await
                            .map(|handle| handle.path().to_path_buf())
                    },
                    Message::SaveFolderSelected,
                )
            }
            Show::SaveAs => Task::perform(
                async {
                    AsyncFileDialog::new()
                        .set_title("Select folder to save session")
                        .set_directory("/tmp")
                        .pick_folder()
                        .await
                        .map(|handle| handle.path().to_path_buf())
                },
                Message::SaveFolderSelected,
            ),
            Show::SaveTemplateAs => {
                self.template_save.open(crate::state::TemplateSaveDialog {
                    name: String::new(),
                });
                self.modal = Some(Show::SaveTemplateAs);
                Task::none()
            }
            Show::Open => Task::perform(
                async {
                    AsyncFileDialog::new()
                        .set_title("Select folder to open session")
                        .set_directory("/tmp")
                        .pick_folder()
                        .await
                        .map(|handle| handle.path().to_path_buf())
                },
                Message::OpenFolderSelected,
            ),
            Show::AddTrack => {
                self.modal = Some(Show::AddTrack);
                self.add_track = crate::track::add::AddTrackView::default();
                self.add_track.set_available_templates(Vec::new());
                self.add_track.set_available_folder_templates(Vec::new());
                Task::batch(vec![
                    Task::perform(
                        async { crate::gui::scan_track_and_folder_templates() },
                        |(tracks, folders)| Message::TrackTemplatesLoaded(tracks, folders),
                    ),
                    maolan_widgets::iced::widget::operation::focus(
                        crate::track::add::AddTrackView::name_input_id(),
                    ),
                ])
            }
            Show::AddFolder => {
                self.modal = Some(Show::AddFolder);
                self.add_track = crate::track::add::AddTrackView::default();
                self.add_track
                    .update(&Message::AddTrack(crate::message::AddTrack::IsFolder(true)));
                self.add_track.set_available_templates(Vec::new());
                self.add_track.set_available_folder_templates(Vec::new());
                Task::batch(vec![
                    Task::perform(
                        async { crate::gui::scan_track_and_folder_templates() },
                        |(tracks, folders)| Message::TrackTemplatesLoaded(tracks, folders),
                    ),
                    maolan_widgets::iced::widget::operation::focus(
                        crate::track::add::AddTrackView::name_input_id(),
                    ),
                ])
            }
            Show::TrackPluginList => {
                self.modal = Some(Show::TrackPluginList);
                #[cfg(unix)]
                self.plugin_scan.selected_lv2_plugins.clear();
                self.plugin_scan.selected_vst3_plugins.clear();
                #[cfg(target_os = "macos")]
                self.plugin_scan.selected_au_plugins.clear();
                self.plugin_scan.selected_clap_plugins.clear();
                Task::none()
            }
            Show::GenericPluginView {
                track_name,
                clip_idx,
                instance_id,
                format,
                plugin_id,
                name,
            } => {
                self.modal = Some(Show::GenericPluginView {
                    track_name: track_name.clone(),
                    clip_idx: *clip_idx,
                    instance_id: *instance_id,
                    format: format.clone(),
                    plugin_id: plugin_id.clone(),
                    name: name.clone(),
                });
                Task::none()
            }
            Show::GenerateAudio => {
                self.generate.generate_audio_prompt_editor = text_editor::Content::new();
                self.generate.generate_audio_tags_input.clear();
                self.generate.generate_audio_cfg_scale_input =
                    maolan_generate::DEFAULT_CFG_SCALE.to_string();
                self.generate.generate_audio_steps_input = 10;
                self.generate.generate_audio_seconds_total_input = 180;
                self.generate.generate_audio_acestep_lm =
                    crate::message::GenerateAudioAceStepLmOption::default();
                {
                    let state = self.state.read().expect("state lock poisoned");
                    self.generate.generate_audio_key_root = state.musical_key.root;
                    self.generate.generate_audio_key_mode = state.musical_key.mode;
                }
                self.generate.generate_audio_in_progress = false;
                self.generate.generate_audio_progress = 0.0;
                self.generate.generate_audio_operation = None;
                self.modal = Some(Show::GenerateAudio);
                Task::none()
            }
            Show::GenerateMidi => {
                self.generate.generate_midi_prompt_editor = text_editor::Content::new();
                self.generate.generate_midi_model =
                    crate::message::GenerateMidiModelOption::TextToMidi;
                self.generate.generate_midi_backend = crate::message::BurnBackendOption::Vulkan;
                {
                    let state = self.state.read().expect("state lock poisoned");
                    self.generate.generate_midi_key_root = state.musical_key.root;
                    self.generate.generate_midi_key_mode = state.musical_key.mode;
                    self.generate.generate_midi_bpm_input = format!("{:.1}", state.tempo);
                    self.generate.generate_midi_time_signature_num_input =
                        state.time_signature_num.to_string();
                    self.generate.generate_midi_time_signature_denom_input =
                        state.time_signature_denom.to_string();
                }
                self.generate.generate_midi_length_seconds_input = "10".to_string();
                self.generate.generate_midi_max_tokens_input = "1024".to_string();
                self.generate.generate_midi_top_p_input = "0.98".to_string();
                self.generate.generate_midi_seed_input = "0".to_string();
                self.generate.generate_midi_in_progress = false;
                self.generate.generate_midi_progress = 0.0;
                self.generate.generate_midi_operation = None;
                self.modal = Some(Show::GenerateMidi);
                Task::none()
            }
            Show::ExportSettings => {
                self.modal = Some(Show::ExportSettings);
                Task::none()
            }
            Show::SessionMetadata => {
                self.modal = Some(Show::SessionMetadata);
                Task::none()
            }
            Show::BranchManager => {
                self.modal = Some(Show::BranchManager);
                Task::none()
            }
            Show::BranchTrackList(branch) => {
                self.modal = Some(Show::BranchTrackList(branch.clone()));
                Task::none()
            }
            Show::Preferences => {
                #[cfg(any(
                    target_os = "linux",
                    target_os = "windows",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "macos"
                ))]
                {
                    let prefs = super::super::super::load_preferences();
                    {
                        let mut state = self.state.write().expect("state lock poisoned");
                        Self::apply_preferred_devices_to_state(&mut state, &prefs);
                    }
                    self.modal = Some(Show::Preferences);
                    Task::perform(
                        async {
                            #[cfg(target_os = "linux")]
                            {
                                (
                                    crate::state::discover_alsa_output_devices(),
                                    crate::state::discover_alsa_input_devices(),
                                )
                            }
                            #[cfg(target_os = "windows")]
                            {
                                (
                                    crate::state::discover_windows_audio_devices(),
                                    crate::state::discover_windows_input_devices(),
                                )
                            }
                            #[cfg(any(target_os = "freebsd", target_os = "openbsd"))]
                            {
                                (
                                    crate::state::discover_output_audio_devices(),
                                    crate::state::discover_input_audio_devices(),
                                )
                            }
                            #[cfg(target_os = "macos")]
                            {
                                (
                                    crate::state::discover_coreaudio_output_devices(),
                                    crate::state::discover_coreaudio_input_devices(),
                                )
                            }
                        },
                        |(output_devices, input_devices)| Message::PreferencesDevicesLoaded {
                            output_devices,
                            input_devices,
                        },
                    )
                }
                #[cfg(not(any(
                    target_os = "linux",
                    target_os = "windows",
                    target_os = "freebsd",
                    target_os = "openbsd",
                    target_os = "macos"
                )))]
                {
                    self.modal = Some(Show::Preferences);
                    Task::none()
                }
            }
            Show::AutosaveRecovery => {
                self.modal = Some(Show::AutosaveRecovery);
                Task::none()
            }
            Show::UnsavedChanges => {
                self.modal = Some(Show::UnsavedChanges);
                Task::none()
            }
            Show::About => {
                self.modal = Some(Show::About);
                Task::none()
            }
            Show::TrackColor { track_name } => {
                self.modal = Some(Show::TrackColor {
                    track_name: track_name.clone(),
                });
                Task::none()
            }
            Show::TrackSettings { track_name, .. } => {
                let (input_latency, output_latency) = self
                    .state
                    .read()
                    .expect("state lock poisoned")
                    .tracks
                    .iter()
                    .find(|track| track.name == *track_name)
                    .map(|track| {
                        (
                            track.extra_input_latency_samples.to_string(),
                            track.extra_output_latency_samples.to_string(),
                        )
                    })
                    .unwrap_or_else(|| ("0".to_string(), "0".to_string()));
                self.modal = Some(Show::TrackSettings {
                    track_name: track_name.clone(),
                    input_latency,
                    output_latency,
                });
                Task::none()
            }
            Show::MpeConfig { track_name } => {
                self.modal = Some(Show::MpeConfig {
                    track_name: track_name.clone(),
                });
                Task::none()
            }
            Show::ApplyTemplate { track_name } => {
                self.modal = Some(Show::ApplyTemplate {
                    track_name: track_name.clone(),
                });
                self.apply_template.open(crate::state::ApplyTemplateDialog {
                    track_name: track_name.clone(),
                    selected_template: None,
                    available_templates: Vec::new(),
                    available_folder_templates: Vec::new(),
                });
                Task::perform(
                    async { crate::gui::scan_track_and_folder_templates() },
                    |(tracks, folders)| Message::TrackTemplatesLoaded(tracks, folders),
                )
            }
        }
    }
}
