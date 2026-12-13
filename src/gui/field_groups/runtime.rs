use super::*;
use crate::gui::*;
use maolan_widgets::iced::widget::{column, row};

impl RecordingPreviewState {
    pub(crate) fn stop_recording_preview(&mut self) {
        self.recording_preview_start_sample = None;
        self.recording_preview_sample = None;
        self.recording_preview_peaks.clear();
    }
}

impl UiState {
    pub(crate) fn refresh_log_viewer_content(&mut self, state: &State) {
        let entries = state
            .read()
            .expect("state lock poisoned")
            .log_entries
            .clone();
        let mut lines = Vec::with_capacity(entries.len());
        let mut highlights = Vec::with_capacity(entries.len());

        for entry in entries {
            let (line, line_highlights) = format_log_entry_for_editor(&entry);
            lines.push(line);
            highlights.push(line_highlights);
        }

        let log_text = lines.join("\n");
        self.log_viewer_content = text_editor::Content::with_text(&log_text);
        self.log_viewer_highlights = LogHighlightSettings { lines: highlights };
    }

    pub(crate) fn should_drive_playback_ui(&self, state: &State) -> bool {
        let state = state.read().expect("state lock poisoned");
        match state.view {
            crate::state::View::Workspace => {
                self.toolbar_visible
                    || self.tracks_visible
                    || self.editor_visible
                    || self.mixer_visible
            }
            crate::state::View::Piano
            | crate::state::View::PitchCorrection
            | crate::state::View::AudioEditor => true,
            _ => false,
        }
    }
    pub(crate) fn rebuild_midi_mappings_report_lines_from_state(&mut self, state: &State) {
        let state = state.read().expect("state lock poisoned");
        let mut lines = Vec::<String>::new();
        let mut push_binding =
            |scope: String, label: &str, binding: &maolan_engine::message::MidiLearnBinding| {
                lines.push(format!(
                    "{scope} {label}: CH{} CC{}",
                    binding.channel + 1,
                    binding.cc
                ));
            };

        if let Some(binding) = state.global_midi_learn_play_pause.as_ref() {
            push_binding("Global".to_string(), "Play/Pause", binding);
        }
        if let Some(binding) = state.global_midi_learn_stop.as_ref() {
            push_binding("Global".to_string(), "Stop", binding);
        }
        if let Some(binding) = state.global_midi_learn_record_toggle.as_ref() {
            push_binding("Global".to_string(), "Record Toggle", binding);
        }

        for track in &state.tracks {
            if let Some(binding) = track.midi_learn_volume.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Volume", binding);
            }
            if let Some(binding) = track.midi_learn_balance.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Balance", binding);
            }
            if let Some(binding) = track.midi_learn_mute.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Mute", binding);
            }
            if let Some(binding) = track.midi_learn_solo.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Solo", binding);
            }
            if let Some(binding) = track.midi_learn_arm.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Arm", binding);
            }
            if let Some(binding) = track.midi_learn_input_monitor.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Input Monitor", binding);
            }
            if let Some(binding) = track.midi_learn_disk_monitor.as_ref() {
                push_binding(format!("Track '{}'", track.name), "Disk Monitor", binding);
            }
        }
        for ((track_name, scene_index), binding) in &state.session_midi_learn_slots {
            push_binding(
                format!("Track '{}'", track_name),
                &format!("Slot {}", scene_index + 1),
                binding,
            );
        }
        for (scene_index, binding) in &state.session_midi_learn_scenes {
            push_binding(
                "Session".to_string(),
                &format!("Scene {}", scene_index + 1),
                binding,
            );
        }
        for (track_name, binding) in &state.session_midi_learn_stop_track {
            push_binding(format!("Track '{}'", track_name), "Stop Track", binding);
        }
        if let Some(binding) = state.session_midi_learn_stop_all.as_ref() {
            push_binding("Session".to_string(), "Stop All Clips", binding);
        }

        if lines.is_empty() {
            lines.push("No MIDI learn bindings".to_string());
        }
        self.midi_mappings_report_lines = lines;
    }
}

impl SessionOpsState {
    pub(crate) fn is_dirty(&self) -> bool {
        self.has_unsaved_changes || self.engine_dirty
    }
}

impl PluginScanState {
    #[cfg(unix)]
    pub(crate) fn track_plugin_list_view(
        &self,
        state: &State,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        let state = state.read().expect("state lock poisoned");
        let title = Maolan::plugin_graph_title(&state);

        let mut lv2_items = Vec::new();
        let filter = self.plugin_list_filter.trim().to_lowercase();
        for plugin in &state.lv2_plugins {
            if !filter.is_empty() {
                let name = plugin.name.to_lowercase();
                let uri = plugin.uri.to_lowercase();
                if !name.contains(&filter) && !uri.contains(&filter) {
                    continue;
                }
            }
            let is_selected = self.selected_lv2_plugins.contains(&plugin.uri);
            let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                text(if is_selected { "[x]" } else { "[ ]" }),
                text(format!(
                    "{} (a:{}/{}, m:{}/{})",
                    plugin.name,
                    plugin.audio_inputs,
                    plugin.audio_outputs,
                    plugin.midi_inputs,
                    plugin.midi_outputs
                ))
                .width(Length::Fill),
            ]
            .spacing(8)
            .width(Length::Fill)
            .into();

            let row_button = if is_selected {
                button(row_content).style(button::primary)
            } else {
                button(row_content).style(button::text)
            };
            lv2_items.push(
                row_button
                    .width(Length::Fill)
                    .on_press(Message::SelectLv2Plugin(plugin.uri.clone()))
                    .into(),
            );
        }
        let lv2_list = column(lv2_items);

        let mut clap_items = Vec::new();
        let clap_filter = filter.clone();
        for plugin in &state.clap_plugins {
            if !clap_filter.is_empty() {
                let name = plugin.name.to_lowercase();
                let id = plugin.id.to_lowercase();
                if !name.contains(&clap_filter) && !id.contains(&clap_filter) {
                    continue;
                }
            }
            let is_selected = self.selected_clap_plugins.contains(&plugin.id);

            let mut capability_icons = String::new();
            if let Some(caps) = &plugin.capabilities {
                if caps.has_gui {
                    capability_icons.push_str("\u{1F5BC} ");
                }
                if caps.has_params {
                    capability_icons.push_str("\u{2699} ");
                }
                if caps.has_state {
                    capability_icons.push_str("\u{1F4BE} ");
                }
            }

            let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                text(if is_selected { "[x]" } else { "[ ]" }),
                text(plugin.name.clone()).width(Length::Fill),
                text(capability_icons),
            ]
            .spacing(8)
            .width(Length::Fill)
            .into();
            let row_button = if is_selected {
                button(row_content).style(button::primary)
            } else {
                button(row_content).style(button::text)
            };
            clap_items.push(
                row_button
                    .width(Length::Fill)
                    .on_press(Message::SelectClapPlugin(plugin.id.clone()))
                    .into(),
            );
        }
        let clap_list = column(clap_items);

        let mut vst3_items = Vec::new();
        let vst3_filter = filter.clone();
        for plugin in &state.vst3_plugins {
            if !vst3_filter.is_empty() {
                let name = plugin.name.to_lowercase();
                let id = plugin.id.to_lowercase();
                if !name.contains(&vst3_filter) && !id.contains(&vst3_filter) {
                    continue;
                }
            }
            let is_selected = self.selected_vst3_plugins.contains(&plugin.id);
            let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                text(if is_selected { "[x]" } else { "[ ]" }),
                text(plugin.name.clone()).width(Length::Fill),
            ]
            .spacing(8)
            .width(Length::Fill)
            .into();
            let row_button = if is_selected {
                button(row_content).style(button::primary)
            } else {
                button(row_content).style(button::text)
            };
            vst3_items.push(
                row_button
                    .width(Length::Fill)
                    .on_press(Message::SelectVst3Plugin(plugin.id.clone()))
                    .into(),
            );
        }
        let vst3_list = column(vst3_items);

        #[cfg(target_os = "macos")]
        let mut au_items = Vec::new();
        #[cfg(target_os = "macos")]
        {
            let au_filter = filter.clone();
            for plugin in &state.au_plugins {
                if !au_filter.is_empty() {
                    let name = plugin.name.to_lowercase();
                    let id = plugin.id.to_lowercase();
                    if !name.contains(&au_filter) && !id.contains(&au_filter) {
                        continue;
                    }
                }
                let is_selected = self.selected_au_plugins.contains(&plugin.id);
                let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                    text(if is_selected { "[x]" } else { "[ ]" }),
                    text(plugin.name.clone()).width(Length::Fill),
                ]
                .spacing(8)
                .width(Length::Fill)
                .into();
                let row_button = if is_selected {
                    button(row_content).style(button::primary)
                } else {
                    button(row_content).style(button::text)
                };
                au_items.push(
                    row_button
                        .width(Length::Fill)
                        .on_press(Message::SelectAuPlugin(plugin.id.clone()))
                        .into(),
                );
            }
        }
        #[cfg(target_os = "macos")]
        let au_list = column(au_items);

        let lv2_column: maolan_widgets::iced::Element<'_, Message> =
            if state.lv2_plugins_unavailable {
                column![
                    text("LV2").size(14),
                    text("LV2 plugin scan is unavailable.").size(12),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            } else {
                column![
                    text("LV2").size(14),
                    scrollable(lv2_list).height(Length::Fill),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            };

        let clap_column: maolan_widgets::iced::Element<'_, Message> =
            if state.clap_plugins_unavailable {
                column![
                    text("CLAP").size(14),
                    text("CLAP plugin scan is unavailable.").size(12),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            } else {
                column![
                    text("CLAP").size(14),
                    scrollable(clap_list).height(Length::Fill),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            };

        let vst3_column: maolan_widgets::iced::Element<'_, Message> =
            if state.vst3_plugins_unavailable {
                column![
                    text("VST3").size(14),
                    text("VST3 plugin scan is unavailable.").size(12),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            } else {
                column![
                    text("VST3").size(14),
                    scrollable(vst3_list).height(Length::Fill),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            };

        #[cfg(target_os = "macos")]
        let au_column: maolan_widgets::iced::Element<'_, Message> = if state.au_plugins_unavailable
        {
            column![
                text("AU").size(14),
                text("AU plugin scan is unavailable.").size(12),
            ]
            .spacing(10)
            .width(Length::FillPortion(1))
            .into()
        } else {
            column![
                text("AU").size(14),
                scrollable(au_list).height(Length::Fill),
            ]
            .spacing(10)
            .width(Length::FillPortion(1))
            .into()
        };

        let selected_count = self.selected_lv2_plugins.len()
            + self.selected_clap_plugins.len()
            + self.selected_vst3_plugins.len()
            + {
                #[cfg(target_os = "macos")]
                {
                    self.selected_au_plugins.len()
                }
                #[cfg(not(target_os = "macos"))]
                {
                    0
                }
            };
        let load = if selected_count == 0 {
            button("Load")
        } else {
            button(text(format!("Load ({})", selected_count)))
                .on_press(Message::LoadSelectedPlugins)
        };

        #[cfg(target_os = "macos")]
        let plugin_columns = row![lv2_column, clap_column, vst3_column, au_column]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill);
        #[cfg(not(target_os = "macos"))]
        let plugin_columns = row![lv2_column, clap_column, vst3_column]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill);

        container(
            column![
                text(title),
                text_input("Filter plugins...", &self.plugin_list_filter)
                    .on_input(Message::FilterPluginList)
                    .width(Length::Fill),
                plugin_columns,
                row![
                    load,
                    button("Close")
                        .on_press(Message::Cancel)
                        .style(button::secondary),
                ]
                .spacing(10),
            ]
            .spacing(10),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }

    #[cfg(not(unix))]
    pub(crate) fn track_plugin_list_view(
        &self,
        state: &State,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        let state = state.read().expect("state lock poisoned");
        let title = Maolan::plugin_graph_title(&state);
        let filter = self.plugin_list_filter.trim().to_lowercase();
        let mut vst3_items = Vec::new();
        for plugin in &state.vst3_plugins {
            if !filter.is_empty() {
                let name = plugin.name.to_lowercase();
                let id = plugin.id.to_lowercase();
                if !name.contains(&filter) && !id.contains(&filter) {
                    continue;
                }
            }
            let is_selected = self.selected_vst3_plugins.contains(&plugin.id);
            let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                text(if is_selected { "[x]" } else { "[ ]" }),
                text(plugin.name.clone()).width(Length::Fill),
            ]
            .spacing(8)
            .width(Length::Fill)
            .into();
            let row_button = if is_selected {
                button(row_content).style(button::primary)
            } else {
                button(row_content).style(button::text)
            };
            vst3_items.push(
                row_button
                    .width(Length::Fill)
                    .on_press(Message::SelectVst3Plugin(plugin.id.clone()))
                    .into(),
            );
        }
        let vst3_list = column(vst3_items);

        let mut clap_items = Vec::new();
        let clap_filter = filter.clone();
        for plugin in &state.clap_plugins {
            if !clap_filter.is_empty() {
                let name = plugin.name.to_lowercase();
                let id = plugin.id.to_lowercase();
                if !name.contains(&clap_filter) && !id.contains(&clap_filter) {
                    continue;
                }
            }
            let is_selected = self.selected_clap_plugins.contains(&plugin.id);

            let mut capability_icons = String::new();
            if let Some(caps) = &plugin.capabilities {
                if caps.has_gui {
                    capability_icons.push_str("\u{1F5BC} ");
                }
                if caps.has_params {
                    capability_icons.push_str("\u{2699} ");
                }
                if caps.has_state {
                    capability_icons.push_str("\u{1F4BE} ");
                }
            }

            let row_content: maolan_widgets::iced::Element<'_, Message> = row![
                text(if is_selected { "[x]" } else { "[ ]" }),
                text(plugin.name.clone()).width(Length::Fill),
                text(capability_icons),
            ]
            .spacing(8)
            .width(Length::Fill)
            .into();
            let row_button = if is_selected {
                button(row_content).style(button::primary)
            } else {
                button(row_content).style(button::text)
            };
            clap_items.push(
                row_button
                    .width(Length::Fill)
                    .on_press(Message::SelectClapPlugin(plugin.id.clone()))
                    .into(),
            );
        }
        let clap_list = column(clap_items);

        let clap_column: maolan_widgets::iced::Element<'_, Message> =
            if state.clap_plugins_unavailable {
                column![
                    text("CLAP").size(14),
                    text("CLAP plugin scan is unavailable.").size(12),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            } else {
                column![
                    text("CLAP").size(14),
                    scrollable(clap_list).height(Length::Fill),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            };

        let vst3_column: maolan_widgets::iced::Element<'_, Message> =
            if state.vst3_plugins_unavailable {
                column![
                    text("VST3").size(14),
                    text("VST3 plugin scan is unavailable.").size(12),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            } else {
                column![
                    text("VST3").size(14),
                    scrollable(vst3_list).height(Length::Fill),
                ]
                .spacing(10)
                .width(Length::FillPortion(1))
                .into()
            };

        let selected_count = self.selected_clap_plugins.len() + self.selected_vst3_plugins.len();
        let load = if selected_count == 0 {
            button("Load")
        } else {
            button(text(format!("Load ({})", selected_count)))
                .on_press(Message::LoadSelectedPlugins)
        };

        let plugin_columns = row![clap_column, vst3_column]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill);

        container(
            column![
                text(title),
                text_input("Filter plugins...", &self.plugin_list_filter)
                    .on_input(Message::FilterPluginList)
                    .width(Length::Fill),
                plugin_columns,
                row![
                    load,
                    button("Close")
                        .on_press(Message::Cancel)
                        .style(button::secondary),
                ]
                .spacing(10),
            ]
            .spacing(10),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}

impl TransferState {
    pub(crate) fn selected_formats(&self) -> Vec<ExportFormat> {
        let mut formats = Vec::new();
        if self.export_format_wav {
            formats.push(ExportFormat::Wav);
        }
        if self.export_format_flac {
            formats.push(ExportFormat::Flac);
        }
        if self.export_format_mp3 {
            formats.push(ExportFormat::Mp3);
        }
        if self.export_format_ogg {
            formats.push(ExportFormat::Ogg);
        }
        formats
    }

    pub(crate) fn available_hw_out_ports(state: &State) -> Vec<usize> {
        let channels = state
            .read()
            .expect("state lock poisoned")
            .hw_out
            .as_ref()
            .map(|hw| hw.channels)
            .unwrap_or(0);
        (0..channels).collect()
    }

    pub(crate) fn default_hw_out_ports(state: &State) -> BTreeSet<usize> {
        Self::available_hw_out_ports(state)
            .into_iter()
            .take(2)
            .collect()
    }

    pub(crate) fn normalize_hw_out_ports(&mut self, state: &State) {
        let available: BTreeSet<usize> = Self::available_hw_out_ports(state).into_iter().collect();
        self.export_hw_out_ports
            .retain(|port| available.contains(port));
        if self.export_hw_out_ports.is_empty() {
            self.export_hw_out_ports = Self::default_hw_out_ports(state);
        }
    }

    pub(crate) fn adjust_bit_depth_if_needed(&mut self) {
        let selected = self.selected_formats();
        let valid_bit_depths = Maolan::export_bit_depth_options(&selected);
        if !valid_bit_depths.contains(&self.export_bit_depth)
            && let Some(first) = valid_bit_depths.first().copied()
        {
            self.export_bit_depth = first;
        }
    }
}
