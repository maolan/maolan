use super::*;
use maolan_widgets::iced::widget::column;

impl Maolan {
    pub(super) fn generate_audio_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_ready = self.session_dir.is_some();
        let progress_label = if self.generate.generate_audio_in_progress {
            if let Some(operation) = self.generate.generate_audio_operation.as_deref() {
                format!(
                    "{} ({:.0}%)",
                    operation,
                    (self.generate.generate_audio_progress * 100.0).clamp(0.0, 100.0)
                )
            } else {
                format!(
                    "Generating ({:.0}%)",
                    (self.generate.generate_audio_progress * 100.0).clamp(0.0, 100.0)
                )
            }
        } else {
            "Open or save a session before generating audio.".to_string()
        };
        let prompt_label = "Lyrics";
        let generate_button = if self.generate.generate_audio_in_progress || !session_ready {
            button("Generate")
        } else {
            button("Generate").on_press(Message::GenerateAudioSubmit)
        };
        let cancel_button = if self.generate.generate_audio_in_progress {
            button("Cancel")
                .on_press(Message::GenerateAudioCancel)
                .style(button::danger)
        } else {
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary)
        };

        container(
            scrollable(
                column![
                    text("Generate Audio").size(16),
                    row![
                        text("Model:"),
                        pick_list(
                            GenerateAudioModelOption::ALL.to_vec(),
                            Some(self.generate.generate_audio_model),
                            Message::GenerateAudioModelSelected
                        )
                        .placeholder("Choose model")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    if self
                        .generate
                        .generate_audio_model
                        .uses_acestep_lm_selector()
                    {
                        row![
                            text("LM:"),
                            pick_list(
                                GenerateAudioAceStepLmOption::ALL.to_vec(),
                                Some(self.generate.generate_audio_acestep_lm),
                                Message::GenerateAudioAceStepLmSelected
                            )
                            .placeholder("Choose LM")
                            .width(Length::Fill),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center)
                    } else {
                        row![]
                    },
                    text_editor(&self.generate.generate_audio_prompt_editor)
                        .on_action(Message::GenerateAudioPromptAction)
                        .height(Length::Fixed(120.0))
                        .placeholder(prompt_label),
                    text_input("Tags (optional)", &self.generate.generate_audio_tags_input)
                        .on_input(Message::GenerateAudioTagsInput)
                        .width(Length::Fill),
                    row![
                        text("Backend:"),
                        pick_list(
                            BurnBackendOption::ALL.to_vec(),
                            Some(self.generate.generate_audio_backend),
                            Message::GenerateAudioBackendSelected
                        )
                        .placeholder("Choose backend")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Key:"),
                        pick_list(
                            NoteName::ALL.to_vec(),
                            Some(self.generate.generate_audio_key_root),
                            Message::GenerateAudioKeyRootChanged
                        )
                        .placeholder("Root")
                        .width(Length::Fill),
                        pick_list(
                            KeyMode::ALL.to_vec(),
                            Some(self.generate.generate_audio_key_mode),
                            Message::GenerateAudioKeyModeChanged
                        )
                        .placeholder("Mode")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("CFG scale"),
                        number_input_f32(
                            &self.generate.generate_audio_cfg_scale_input,
                            0.0..=20.0,
                            0.1,
                            Message::GenerateAudioCfgScaleInput
                        ),
                        text("Steps:"),
                        number_input(
                            &self.generate.generate_audio_steps_input,
                            1..=50,
                            Message::GenerateAudioStepsInput
                        ),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seconds total:"),
                        number_input(
                            &self.generate.generate_audio_seconds_total_input,
                            1..=600,
                            Message::GenerateAudioSecondsTotalInput
                        ),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    text(progress_label),
                    if self.generate.generate_audio_in_progress {
                        container(progress_bar(
                            0.0..=1.0,
                            self.generate.generate_audio_progress.clamp(0.0, 1.0),
                        ))
                        .width(Length::Fill)
                    } else {
                        container(progress_bar(0.0..=1.0, 0.0)).width(Length::Fill)
                    },
                    row![generate_button, cancel_button].spacing(10),
                ]
                .align_x(maolan_widgets::iced::Alignment::Start)
                .spacing(12),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(12)
        .width(Length::Fixed(360.0))
        .height(Length::Fill)
        .into()
    }

    pub(super) fn generate_midi_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let session_ready = self.session_dir.is_some();
        let progress_label = if self.generate.generate_midi_in_progress {
            if let Some(operation) = self.generate.generate_midi_operation.as_deref() {
                format!(
                    "{} ({:.0}%)",
                    operation,
                    (self.generate.generate_midi_progress * 100.0).clamp(0.0, 100.0)
                )
            } else {
                format!(
                    "Generating ({:.0}%)",
                    (self.generate.generate_midi_progress * 100.0).clamp(0.0, 100.0)
                )
            }
        } else {
            "Open or save a session before generating MIDI.".to_string()
        };
        let generate_button = if self.generate.generate_midi_in_progress || !session_ready {
            button("Generate")
        } else {
            button("Generate").on_press(Message::GenerateMidiSubmit)
        };
        let cancel_button = if self.generate.generate_midi_in_progress {
            button("Cancel")
                .on_press(Message::GenerateMidiCancel)
                .style(button::danger)
        } else {
            button("Close")
                .on_press(Message::Cancel)
                .style(button::secondary)
        };

        let model_specific_inputs: maolan_widgets::iced::Element<'_, Message> =
            match self.generate.generate_midi_model {
                GenerateMidiModelOption::TextToMidi => column![
                    row![
                        text("Length (s):"),
                        text_input("10", &self.generate.generate_midi_length_seconds_input)
                            .on_input(Message::GenerateMidiLengthSecondsInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seed:"),
                        text_input("0", &self.generate.generate_midi_seed_input)
                            .on_input(Message::GenerateMidiSeedInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                ]
                .spacing(12)
                .into(),
                GenerateMidiModelOption::MidiLlm => column![
                    row![
                        text("Max tokens:"),
                        text_input("1024", &self.generate.generate_midi_max_tokens_input)
                            .on_input(Message::GenerateMidiMaxTokensInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Top-p:"),
                        text_input("0.98", &self.generate.generate_midi_top_p_input)
                            .on_input(Message::GenerateMidiTopPInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Seed:"),
                        text_input("0", &self.generate.generate_midi_seed_input)
                            .on_input(Message::GenerateMidiSeedInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                ]
                .spacing(12)
                .into(),
            };

        container(
            scrollable(
                column![
                    text("Generate MIDI").size(16),
                    row![
                        text("Model:"),
                        pick_list(
                            GenerateMidiModelOption::ALL.to_vec(),
                            Some(self.generate.generate_midi_model),
                            Message::GenerateMidiModelSelected
                        )
                        .placeholder("Choose model")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    text_editor(&self.generate.generate_midi_prompt_editor)
                        .on_action(Message::GenerateMidiPromptAction)
                        .height(Length::Fixed(120.0))
                        .placeholder("Prompt"),
                    row![
                        text("Backend:"),
                        pick_list(
                            BurnBackendOption::ALL.to_vec(),
                            Some(self.generate.generate_midi_backend),
                            Message::GenerateMidiBackendSelected
                        )
                        .placeholder("Choose backend")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Key:"),
                        pick_list(
                            NoteName::ALL.to_vec(),
                            Some(self.generate.generate_midi_key_root),
                            Message::GenerateMidiKeyRootChanged
                        )
                        .placeholder("Root")
                        .width(Length::Fill),
                        pick_list(
                            KeyMode::ALL.to_vec(),
                            Some(self.generate.generate_midi_key_mode),
                            Message::GenerateMidiKeyModeChanged
                        )
                        .placeholder("Mode")
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("BPM:"),
                        text_input("120", &self.generate.generate_midi_bpm_input)
                            .on_input(Message::GenerateMidiBpmInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    row![
                        text("Time signature:"),
                        text_input("4", &self.generate.generate_midi_time_signature_num_input)
                            .on_input(Message::GenerateMidiTimeSignatureNumInput)
                            .width(Length::Fill),
                        text("/"),
                        text_input("4", &self.generate.generate_midi_time_signature_denom_input)
                            .on_input(Message::GenerateMidiTimeSignatureDenomInput)
                            .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(maolan_widgets::iced::Alignment::Center),
                    model_specific_inputs,
                    text(progress_label),
                    if self.generate.generate_midi_in_progress {
                        container(progress_bar(
                            0.0..=1.0,
                            self.generate.generate_midi_progress.clamp(0.0, 1.0),
                        ))
                        .width(Length::Fill)
                    } else {
                        container(progress_bar(0.0..=1.0, 0.0)).width(Length::Fill)
                    },
                    row![generate_button, cancel_button].spacing(10),
                ]
                .align_x(maolan_widgets::iced::Alignment::Start)
                .spacing(12),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(12)
        .width(Length::Fixed(360.0))
        .height(Length::Fill)
        .into()
    }
}
