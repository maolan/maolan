use super::*;

pub(crate) fn load_preferences() -> AppPreferences {
    let cfg = config::Config::load().unwrap_or_default();
    AppPreferences {
        osc_enabled: cfg.osc_enabled,
        midi_timecode_enabled: cfg.midi_timecode_enabled,
        midi_timecode_output_enabled: cfg.midi_timecode_output_enabled,
        midi_clock_enabled: cfg.midi_clock_enabled,
        midi_clock_output_enabled: cfg.midi_clock_output_enabled,
        midi_timecode_frame_rate: cfg.midi_timecode_frame_rate,
        midi_timecode_offset_seconds: cfg.midi_timecode_offset_seconds,
        waveform_log_scale: cfg.waveform_log_scale,
        default_export_sample_rate_hz: cfg.default_export_sample_rate_hz,
        default_snap_mode: cfg.default_snap_mode,
        default_midi_snap_mode: cfg.default_midi_snap_mode,
        default_audio_bit_depth: cfg.default_audio_bit_depth,
        default_output_device_id: cfg.default_output_device_id,
        default_input_device_id: cfg.default_input_device_id,
        recent_session_paths: cfg.recent_session_paths,
        shortcut_overrides: cfg.shortcut_overrides,
    }
}

pub(crate) fn scan_templates() -> Vec<String> {
    let templates_dir = crate::config::daw_config_dir()
        .map(|dir| dir.join("session_templates"))
        .unwrap_or_default();

    let Ok(entries) = std::fs::read_dir(&templates_dir) else {
        return vec![];
    };

    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_dir() && path.join("main.json").is_file() {
                path.file_name()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn scan_track_templates() -> Vec<String> {
    let templates_dir = crate::config::daw_config_dir()
        .map(|dir| dir.join("track_templates"))
        .unwrap_or_default();

    let Ok(entries) = std::fs::read_dir(&templates_dir) else {
        return vec![];
    };

    entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if path.is_dir() && path.join("track.json").is_file() {
                path.file_name()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect()
}

pub(crate) fn is_track_template_folder(template_name: &str) -> bool {
    let path = crate::config::daw_config_dir()
        .map(|dir| {
            dir.join("track_templates")
                .join(template_name)
                .join("track.json")
        })
        .unwrap_or_default();
    let Ok(file) = std::fs::File::open(&path) else {
        return false;
    };
    let reader = std::io::BufReader::new(file);
    let Ok(json): Result<serde_json::Value, _> = serde_json::from_reader(reader) else {
        return false;
    };
    json.get("track")
        .and_then(|t| t.get("is_folder"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

pub(crate) fn scan_track_and_folder_templates() -> (Vec<String>, Vec<String>) {
    let all = scan_track_templates();
    let mut track_templates = Vec::new();
    let mut folder_templates = Vec::new();
    for name in all {
        if is_track_template_folder(&name) {
            folder_templates.push(name);
        } else {
            track_templates.push(name);
        }
    }
    (track_templates, folder_templates)
}

impl Maolan {
    pub(super) fn preferences_auto_device_option() -> PreferencesDeviceOption {
        PreferencesDeviceOption {
            id: PREF_DEVICE_AUTO_ID.to_string(),
            label: "Auto".to_string(),
        }
    }

    pub(super) fn preferences_selected_device_option(
        options: &[PreferencesDeviceOption],
        selected_id: Option<&str>,
    ) -> Option<PreferencesDeviceOption> {
        let selected_id = selected_id.unwrap_or(PREF_DEVICE_AUTO_ID);
        options.iter().find(|opt| opt.id == selected_id).cloned()
    }

    pub(super) fn preferences_output_device_options(&self) -> Vec<PreferencesDeviceOption> {
        let mut options = vec![Self::preferences_auto_device_option()];
        let state = self.state.read().expect("state lock poisoned");
        #[cfg(unix)]
        {
            options.extend(state.available_hw.iter().map(|hw| PreferencesDeviceOption {
                id: hw.id.clone(),
                label: hw.label.clone(),
            }));
        }
        #[cfg(not(unix))]
        {
            options.extend(state.available_hw.iter().map(|hw| PreferencesDeviceOption {
                id: hw.clone(),
                label: hw.clone(),
            }));
        }
        options
    }

    pub(super) fn preferences_input_device_options(&self) -> Vec<PreferencesDeviceOption> {
        let mut options = vec![Self::preferences_auto_device_option()];
        let state = self.state.read().expect("state lock poisoned");
        #[cfg(unix)]
        {
            options.extend(
                state
                    .available_input_hw
                    .iter()
                    .map(|hw| PreferencesDeviceOption {
                        id: hw.id.clone(),
                        label: hw.label.clone(),
                    }),
            );
        }
        #[cfg(target_os = "windows")]
        {
            options.extend(
                state
                    .available_input_hw
                    .iter()
                    .map(|hw| PreferencesDeviceOption {
                        id: hw.clone(),
                        label: hw.clone(),
                    }),
            );
        }
        options
    }

    pub(super) fn apply_preferred_devices_to_state(state: &mut StateData, prefs: &AppPreferences) {
        #[cfg(any(unix, target_os = "windows"))]
        {
            let bits = if AUDIO_BIT_DEPTH_OPTIONS.contains(&prefs.default_audio_bit_depth) {
                prefs.default_audio_bit_depth
            } else {
                audio_defaults::BIT_DEPTH
            };
            state.oss_bits = bits;
        }
        if let Some(device_id) = prefs.default_output_device_id.as_deref() {
            #[cfg(unix)]
            if let Some(selected) = state
                .available_hw
                .iter()
                .find(|hw| hw.id == device_id)
                .cloned()
            {
                state.selected_hw = Some(selected);
            }
            #[cfg(not(unix))]
            if state.available_hw.iter().any(|hw| hw == device_id) {
                state.selected_hw = Some(device_id.to_string());
            }
        }
        if let Some(device_id) = prefs.default_input_device_id.as_deref() {
            #[cfg(unix)]
            if let Some(selected) = state
                .available_input_hw
                .iter()
                .find(|hw| hw.id == device_id)
                .cloned()
            {
                state.selected_input_hw = Some(selected);
            }
            #[cfg(target_os = "windows")]
            if state.available_input_hw.iter().any(|hw| hw == device_id) {
                state.selected_input_hw = Some(device_id.to_string());
            }
        }
        #[cfg(unix)]
        if let Some(selected) = state.selected_hw.as_ref()
            && let Some(bits) = selected.preferred_bits()
        {
            state.oss_bits = bits;
        }
        #[cfg(target_os = "windows")]
        if let Some(selected) = state.selected_hw.as_ref() {
            state.oss_bits = crate::state::discover_windows_output_bit_depths(selected)
                .first()
                .copied()
                .unwrap_or(state.oss_bits);
        }
    }

    pub(super) fn preferences_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let output_options = self.preferences_output_device_options();
        let selected_output = Self::preferences_selected_device_option(
            &output_options,
            self.prefs_default_output_device_id.as_deref(),
        );
        let input_options = self.preferences_input_device_options();
        let selected_input = Self::preferences_selected_device_option(
            &input_options,
            self.prefs_default_input_device_id.as_deref(),
        );
        let mut preferences_column = Column::new()
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12);
        preferences_column = preferences_column.push(text("Preferences").size(16));
        preferences_column = preferences_column.push(
            row![
                checkbox(self.prefs_osc_enabled)
                    .label("Enable OSC")
                    .on_toggle(Message::PreferencesOscEnabledToggled),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("MIDI timecode (MTC):"),
                horizontal_multi_toggler(
                    ["Off", "Follow", "Master"],
                    match self.prefs_midi_timecode_master {
                        Some(true) => 2,
                        Some(false) => 1,
                        None => 0,
                    },
                    |index| {
                        Message::PreferencesMidiTimecodeModeSelected(match index {
                            2 => Some(true),
                            1 => Some(false),
                            _ => None,
                        })
                    },
                )
                .label_position(LabelPosition::Right),
                text("Frame rate:"),
                pick_list(
                    [
                        FrameRate::Fps24,
                        FrameRate::Fps25,
                        FrameRate::Fps2997Drop,
                        FrameRate::Fps30,
                    ],
                    Some(self.prefs_midi_timecode_frame_rate),
                    Message::PreferencesMidiTimecodeFrameRateSelected,
                )
                .width(Length::Fixed(220.0)),
                text("Offset (seconds):"),
                text_input("0", &self.prefs_midi_timecode_offset_input)
                    .on_input(Message::PreferencesMidiTimecodeOffsetChanged)
                    .width(Length::Fixed(90.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("MIDI Clock:"),
                horizontal_multi_toggler(
                    ["Off", "Follow", "Master"],
                    match self.prefs_midi_clock_master {
                        Some(true) => 2,
                        Some(false) => 1,
                        None => 0,
                    },
                    |index| {
                        Message::PreferencesMidiClockModeSelected(match index {
                            2 => Some(true),
                            1 => Some(false),
                            _ => None,
                        })
                    },
                )
                .label_position(LabelPosition::Right),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default export sample rate (Hz):"),
                pick_list(
                    STANDARD_EXPORT_SAMPLE_RATES.to_vec(),
                    Some(self.prefs_export_sample_rate_hz),
                    Message::PreferencesSampleRateSelected
                )
                .placeholder("Choose sample rate")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default clip snap mode:"),
                pick_list(
                    SNAP_MODE_ALL.to_vec(),
                    Some(self.prefs_snap_mode),
                    Message::PreferencesSnapModeSelected
                )
                .placeholder("Choose snap mode")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                text("Default MIDI snap mode:"),
                pick_list(
                    SNAP_MODE_ALL.to_vec(),
                    Some(self.prefs_midi_snap_mode),
                    Message::PreferencesMidiSnapModeSelected
                )
                .placeholder("Choose snap mode")
                .width(Length::Fixed(220.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        #[cfg(unix)]
        {
            preferences_column = preferences_column.push(
                row![
                    text("Default bit depth:"),
                    pick_list(
                        AUDIO_BIT_DEPTH_OPTIONS.to_vec(),
                        Some(self.prefs_audio_bit_depth),
                        Message::PreferencesBitDepthSelected
                    )
                    .placeholder("Choose bit depth")
                    .width(Length::Fixed(220.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
            );
        }
        if platform_caps::HAS_SEPARATE_AUDIO_INPUT_DEVICE {
            preferences_column = preferences_column.push(
                row![
                    text("Default input device:"),
                    pick_list(
                        input_options,
                        selected_input,
                        Message::PreferencesInputDeviceSelected
                    )
                    .placeholder("Choose input device")
                    .width(Length::Fixed(320.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
            );
        } else {
            preferences_column = preferences_column.push(
                row![text("")]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
            );
        }
        preferences_column = preferences_column.push(
            row![
                text("Default output device:"),
                pick_list(
                    output_options,
                    selected_output,
                    Message::PreferencesOutputDeviceSelected
                )
                .placeholder("Choose output device")
                .width(Length::Fixed(320.0)),
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
        );
        preferences_column = preferences_column.push(
            row![
                button("Save").on_press(Message::PreferencesSave),
                button("Cancel")
                    .on_press(Message::Cancel)
                    .style(button::secondary),
            ]
            .spacing(10),
        );
        container(preferences_column)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }
}
