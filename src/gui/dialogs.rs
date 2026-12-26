use super::*;
use maolan_widgets::iced::widget::column;

impl Maolan {
    pub(super) fn session_metadata_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        container(
            column![
                text("Session Metadata").size(16),
                row![
                    text("Author:"),
                    text_input("Author", &state.session_author)
                        .on_input(Message::SessionMetadataAuthorInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Album:"),
                    text_input("Album", &state.session_album)
                        .on_input(Message::SessionMetadataAlbumInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Year:"),
                    text_input("Year", &state.session_year)
                        .on_input(Message::SessionMetadataYearInput)
                        .width(Length::Fixed(120.0)),
                    text("Track #:"),
                    text_input("Track number", &state.session_track_number)
                        .on_input(Message::SessionMetadataTrackNumberInput)
                        .width(Length::Fixed(120.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Genre:"),
                    text_input("Genre", &state.session_genre)
                        .on_input(Message::SessionMetadataGenreInput)
                        .width(Length::Fixed(260.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Song scale:"),
                    pick_list(
                        PIANO_SCALE_ROOT_ALL.to_vec(),
                        Some(state.piano_scale_root),
                        Message::PianoScaleRootSelected
                    )
                    .width(Length::Fixed(90.0)),
                    pick_list(
                        crate::message::PianoScale::ALL.to_vec(),
                        Some(state.piano_scale),
                        Message::PianoScaleSelected,
                    )
                    .width(Length::Fixed(190.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    button("Save").on_press(Message::SessionMetadataSave),
                    button("Cancel")
                        .on_press(Message::Cancel)
                        .style(button::secondary),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn branch_manager_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let mut branches: Vec<String> = Vec::new();
        if let Some(session_dir) = self.session_dir.as_ref() {
            if let Ok(entries) = std::fs::read_dir(session_dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file()
                        && let Some(name) = path.file_stem().and_then(|s| s.to_str())
                        && let Some(ext) = path.extension().and_then(|s| s.to_str())
                        && ext == "json"
                        && name != ".maolan"
                    {
                        branches.push(name.to_string());
                    }
                }
            }
            branches.sort();
        }

        let current = self.session_branch.clone();
        let mut branch_rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();
        for branch in branches {
            if branch == current {
                branch_rows.push(
                    row![text(format!("{} (current)", branch)).width(Length::Fill),]
                        .spacing(4)
                        .align_y(maolan_widgets::iced::Alignment::Center)
                        .into(),
                );
            } else {
                branch_rows.push(
                    row![
                        text(branch.clone()).width(Length::Fill),
                        button("Switch")
                            .on_press(Message::BranchSwitch(branch.clone()))
                            .style(button::secondary),
                        button("Tracks")
                            .on_press(Message::Show(Show::BranchTrackList(branch.clone())))
                            .style(button::secondary),
                        button("Merge")
                            .on_press(Message::BranchMerge(branch.clone()))
                            .style(button::secondary),
                        button("Reset")
                            .on_press(Message::BranchResetHard(branch.clone()))
                            .style(button::danger),
                    ]
                    .spacing(4)
                    .align_y(maolan_widgets::iced::Alignment::Center)
                    .into(),
                );
            }
        }

        let content = column![
            text("Branches").size(16),
            text(format!("Current: {}", current)),
            text("Existing branches:"),
            column(branch_rows).spacing(6).width(Length::Fixed(400.0)),
            row![
                text_input("new branch name", &self.session_ops.pending_branch_input)
                    .on_input(Message::BranchInput)
                    .width(Length::Fixed(200.0)),
                button("Create").on_press(Message::BranchCreate(
                    self.session_ops.pending_branch_input.clone()
                ))
            ]
            .spacing(10)
            .align_y(maolan_widgets::iced::Alignment::Center),
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary),
        ]
        .align_x(maolan_widgets::iced::Alignment::Start)
        .spacing(12);

        container(content)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }

    pub(super) fn branch_track_list_view(
        &self,
        branch: &str,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        let mut track_rows: Vec<maolan_widgets::iced::Element<'_, Message>> = Vec::new();

        if let Some(session_dir) = self.session_dir.as_ref() {
            let branch_file = session_dir.join(format!("{}.json", branch));
            if branch_file.exists()
                && let Ok(file) = std::fs::File::open(&branch_file)
            {
                let reader = std::io::BufReader::new(file);
                if let Ok(json) = serde_json::from_reader::<_, serde_json::Value>(reader)
                    && let Some(tracks) = json.get("tracks").and_then(|v| v.as_array())
                {
                    for track in tracks {
                        if let Some(name) =
                            track.get("name").and_then(|v| v.as_str()).map(String::from)
                        {
                            track_rows.push(
                                row![
                                    text(name.clone()).width(Length::Fill),
                                    button("Copy")
                                        .on_press(Message::BranchCopyTrack {
                                            branch: branch.to_string(),
                                            track_name: name,
                                        })
                                        .style(button::secondary),
                                ]
                                .spacing(10)
                                .align_y(maolan_widgets::iced::Alignment::Center)
                                .into(),
                            );
                        }
                    }
                }
            }
        }

        let content = column![
            text(format!("Tracks in '{}'", branch)).size(16),
            column(track_rows).spacing(6).width(Length::Fixed(400.0)),
            button("Back")
                .on_press(Message::Show(Show::BranchManager))
                .style(button::secondary),
        ]
        .align_x(maolan_widgets::iced::Alignment::Start)
        .spacing(12);

        container(content)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(maolan_widgets::iced::Alignment::Center)
            .align_y(maolan_widgets::iced::Alignment::Center)
            .into()
    }

    pub(super) fn autosave_recovery_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_label = self
            .session_ops
            .pending_recovery_session_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "<unknown session>".to_string());
        container(
            column![
                text("Autosave Recovery").size(16),
                text(format!(
                    "A newer autosave snapshot was found for:\n{}",
                    session_label
                )),
                row![
                    button("Recover Latest").on_press(Message::RecoverAutosaveSnapshot),
                    button("Ignore").on_press(Message::RecoverAutosaveIgnore),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn about_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        container(
            column![
                text("Maolan DAW").size(20),
                text(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(12),
                text("License: BSD 2-Clause License").size(12),
                button(text("https://maolan.rs").color(Color::from_rgb(0.36, 0.66, 0.98)))
                    .on_press(Message::OpenUrl("https://maolan.rs".to_string()))
                    .style(button::text),
                button("Close")
                    .on_press(Message::Cancel)
                    .style(button::secondary),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn track_color_view(
        &self,
        track_name: String,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let track = state.tracks.iter().find(|t| t.name == track_name);
        let current_color = track
            .and_then(|t| t.color)
            .unwrap_or(Color::from_rgb(0.5, 0.5, 0.5));
        drop(state);
        let color_track_name = track_name.clone();
        container(
            column![
                text(format!("Color for {}", track_name)).size(16),
                color_picker_with_change(
                    true,
                    current_color,
                    container("").width(Length::Fill).height(Length::Fill),
                    Message::TrackColorClear(track_name),
                    move |_color| Message::Cancel,
                    move |color| Message::TrackColorChanged {
                        track_name: color_track_name.clone(),
                        color: Some(color),
                    },
                ),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn track_settings_view(
        &self,
        track_name: String,
        input_latency: String,
        output_latency: String,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        container(
            column![
                text(format!("Settings for {}", track_name)).size(16),
                row![
                    text("Extra input latency (samples):").width(Length::Fixed(220.0)),
                    text_input("0", &input_latency)
                        .on_input(Message::TrackSettingsInputLatencyChanged)
                        .width(Length::Fixed(120.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Extra output latency (samples):").width(Length::Fixed(220.0)),
                    text_input("0", &output_latency)
                        .on_input(Message::TrackSettingsOutputLatencyChanged)
                        .width(Length::Fixed(120.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    button("Apply").on_press(Message::TrackSettingsApply),
                    button("Cancel")
                        .on_press(Message::Cancel)
                        .style(button::secondary),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn mpe_config_view(
        &self,
        track_name: String,
    ) -> maolan_widgets::iced::Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let Some(track) = state.tracks.iter().find(|t| t.name == track_name) else {
            drop(state);
            return container(text("Track not found"))
                .style(|_theme| crate::style::app_background())
                .padding(20)
                .into();
        };
        let mpe_state = track.mpe_state.clone();
        let lower_member_count = mpe_state
            .lower()
            .map(|z| z.member_channels.clone().count() as u8)
            .unwrap_or(0);
        let upper_member_count = mpe_state
            .upper()
            .map(|z| z.member_channels.clone().count() as u8)
            .unwrap_or(0);
        let lower_sensitivity = mpe_state
            .lower()
            .map(|z| z.manager_pitch_bend_semitones)
            .unwrap_or(maolan_engine::midi::mpe::MpeZone::DEFAULT_MANAGER_PITCH_BEND_SEMITONES);
        let upper_sensitivity = mpe_state
            .upper()
            .map(|z| z.manager_pitch_bend_semitones)
            .unwrap_or(maolan_engine::midi::mpe::MpeZone::DEFAULT_MANAGER_PITCH_BEND_SEMITONES);
        drop(state);

        let count_options: Vec<u8> = (0..=15).collect();
        let sensitivity_options: Vec<u8> = (0..=96).collect();
        let track_name_lower_count = track_name.clone();
        let track_name_lower_sens = track_name.clone();
        let track_name_upper_count = track_name.clone();
        let track_name_upper_sens = track_name.clone();

        container(
            column![
                text(format!("MPE Configuration for {}", track_name)).size(16),
                row![
                    text("Lower").width(Length::Fixed(80.0)),
                    text("member channels"),
                    pick_list(
                        count_options.clone(),
                        Some(lower_member_count),
                        move |count| Message::MpeConfigSetZone {
                            track_name: track_name_lower_count.clone(),
                            manager_channel: 0,
                            member_count: count,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                    text("pitch-bend semitones"),
                    pick_list(
                        sensitivity_options.clone(),
                        Some(lower_sensitivity),
                        move |semitones| Message::MpeConfigSetPitchBendSensitivity {
                            track_name: track_name_lower_sens.clone(),
                            channel: 0,
                            semitones,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                row![
                    text("Upper").width(Length::Fixed(80.0)),
                    text("member channels"),
                    pick_list(
                        count_options.clone(),
                        Some(upper_member_count),
                        move |count| Message::MpeConfigSetZone {
                            track_name: track_name_upper_count.clone(),
                            manager_channel: 15,
                            member_count: count,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                    text("pitch-bend semitones"),
                    pick_list(
                        sensitivity_options.clone(),
                        Some(upper_sensitivity),
                        move |semitones| Message::MpeConfigSetPitchBendSensitivity {
                            track_name: track_name_upper_sens.clone(),
                            channel: 15,
                            semitones,
                        },
                    )
                    .width(Length::Fixed(80.0)),
                ]
                .spacing(10)
                .align_y(maolan_widgets::iced::Alignment::Center),
                text("Set member channels to 0 to disable a zone.").size(12),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(16),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }

    pub(super) fn unsaved_changes_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_label = self
            .session_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled session".to_string());
        container(
            column![
                text("Unsaved Changes").size(16),
                text(format!(
                    "Session has unsaved changes:\n{}\n\nSave before closing, discard changes, or cancel.",
                    session_label
                )),
                row![
                    button("Save").on_press(Message::ConfirmCloseSave),
                    button("Discard").on_press(Message::ConfirmCloseDiscard),
                    button("Cancel").on_press(Message::ConfirmCloseCancel),
                ]
                .spacing(10),
            ]
            .align_x(maolan_widgets::iced::Alignment::Start)
            .spacing(12),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center)
        .into()
    }
}
