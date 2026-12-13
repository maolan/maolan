use super::*;
use maolan_widgets::iced::widget::column;

impl Maolan {
    pub(super) fn export_bit_depth_options(_formats: &[ExportFormat]) -> Vec<ExportBitDepth> {
        EXPORT_BIT_DEPTH_ALL.to_vec()
    }

    pub(super) fn export_format_extension(format: ExportFormat) -> &'static str {
        match format {
            ExportFormat::Wav => "wav",
            ExportFormat::Flac => "flac",
            ExportFormat::Mp3 => "mp3",
            ExportFormat::Ogg => "ogg",
        }
    }

    /// File extension for an engine-side encode format, used to name the
    /// per-format temp files of the stems bounce.
    pub(super) fn engine_format_extension(
        format: maolan_engine::wav_stream::AudioEncodeFormat,
    ) -> &'static str {
        match format {
            maolan_engine::wav_stream::AudioEncodeFormat::Wav(_) => "wav",
            maolan_engine::wav_stream::AudioEncodeFormat::Flac(_) => "flac",
            maolan_engine::wav_stream::AudioEncodeFormat::OggFlac(_) => "ogg",
            maolan_engine::wav_stream::AudioEncodeFormat::Mp3 => "mp3",
        }
    }

    pub(super) fn export_base_path(path: PathBuf) -> PathBuf {
        let known_ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .is_some_and(|e| matches!(e.as_str(), "wav" | "flac" | "mp3" | "ogg"));
        if known_ext {
            path.with_extension("")
        } else {
            path
        }
    }

    pub(super) fn sanitize_export_component(value: &str) -> String {
        let mut out = String::with_capacity(value.len());
        for ch in value.chars() {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        if out.is_empty() {
            "track".to_string()
        } else {
            out
        }
    }

    pub(super) fn export_settings_view(&self) -> maolan_widgets::iced::Element<'_, Message> {
        let last_message = self
            .state
            .read()
            .expect("state lock poisoned")
            .message
            .clone();
        let selected_formats = self.transfer.selected_formats();
        let bit_depth_options = Self::export_bit_depth_options(&selected_formats);
        let available_hw_out_ports = TransferState::available_hw_out_ports(&self.state);
        let hw_out_column_count = if available_hw_out_ports.len() > 16 {
            4
        } else if available_hw_out_ports.len() > 8 {
            2
        } else {
            1
        };
        let hw_out_rows_per_column = available_hw_out_ports
            .len()
            .div_ceil(hw_out_column_count.max(1));
        let selected_bit_depth = if bit_depth_options.contains(&self.transfer.export_bit_depth) {
            self.transfer.export_bit_depth
        } else {
            bit_depth_options
                .first()
                .copied()
                .unwrap_or(ExportBitDepth::Int24)
        };
        let stem_tracks: Vec<(String, bool, usize, bool)> = {
            fn visit(
                tracks: &[crate::state::Track],
                parent: Option<&str>,
                depth: usize,
                emitted: &mut std::collections::HashSet<String>,
                entries: &mut Vec<(String, bool, usize, bool)>,
            ) {
                for track in tracks.iter().filter(|track| {
                    track.name != crate::consts::state_ids::METRONOME_TRACK_ID
                        && (track.parent_track.as_deref() == parent
                            || (parent.is_none()
                                && track
                                    .parent_track
                                    .as_deref()
                                    .is_some_and(|name| !tracks.iter().any(|t| t.name == name))))
                }) {
                    if !emitted.insert(track.name.clone()) {
                        continue;
                    }
                    entries.push((track.name.clone(), track.muted, depth, track.is_folder));
                    visit(
                        tracks,
                        Some(track.name.as_str()),
                        depth + 1,
                        emitted,
                        entries,
                    );
                }
            }
            let state = self.state.read().expect("state lock poisoned");
            let mut entries = Vec::new();
            visit(
                &state.tracks,
                None,
                0,
                &mut std::collections::HashSet::new(),
                &mut entries,
            );
            entries
        };

        let body = container(
            scrollable(
                container(
                    column![
                        text("Export session").size(16),
                        row![
                            text("Formats:"),
                            checkbox(self.transfer.export_format_wav)
                                .label("WAV")
                                .on_toggle(Message::ExportFormatWavToggled),
                            checkbox(self.transfer.export_format_flac)
                                .label("FLAC")
                                .on_toggle(Message::ExportFormatFlacToggled),
                            checkbox(self.transfer.export_format_mp3)
                                .label("MP3")
                                .on_toggle(Message::ExportFormatMp3Toggled),
                            checkbox(self.transfer.export_format_ogg)
                                .label("OGG")
                                .on_toggle(Message::ExportFormatOggToggled),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Sample rate (Hz):"),
                            pick_list(
                                STANDARD_EXPORT_SAMPLE_RATES.to_vec(),
                                Some(self.transfer.export_sample_rate_hz),
                                Message::ExportSampleRateSelected
                            )
                            .placeholder("Choose sample rate")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Bit depth:"),
                            pick_list(
                                bit_depth_options,
                                Some(selected_bit_depth),
                                Message::ExportBitDepthSelected
                            )
                            .placeholder("Choose bit depth"),
                            text("Dither:"),
                            pick_list(
                                EXPORT_DITHER_ALL.to_vec(),
                                Some(self.transfer.export_dither),
                                Message::ExportDitherSelected
                            )
                            .placeholder("Choose dither"),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Render mode:"),
                            pick_list(
                                EXPORT_RENDER_MODE_ALL.to_vec(),
                                Some(self.transfer.export_render_mode),
                                Message::ExportRenderModeSelected
                            )
                            .placeholder("Choose render mode")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        row![
                            text("Range:"),
                            pick_list(
                                vec![
                                    ExportRange::Session,
                                    ExportRange::Loop,
                                    ExportRange::Punch,
                                    ExportRange::All,
                                ],
                                Some(self.transfer.export_range),
                                Message::ExportRangeSelected
                            )
                            .placeholder("Choose range")
                            .width(Length::Fixed(220.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        if matches!(self.transfer.export_render_mode, ExportRenderMode::Mixdown) {
                            container(
                                column![
                                    text("Export hw:out ports:"),
                                    if available_hw_out_ports.is_empty() {
                                        maolan_widgets::iced::Element::from(text(
                                            "No hardware output ports are available.",
                                        ))
                                    } else {
                                        maolan_widgets::iced::Element::from(row(
                                            available_hw_out_ports
                                                .chunks(hw_out_rows_per_column.max(1))
                                                .map(|ports| {
                                                    column(
                                                        ports
                                                            .iter()
                                                            .map(|port| {
                                                                checkbox(
                                                                    self.transfer.export_hw_out_ports
                                                                        .contains(port),
                                                                )
                                                                .label(format!(
                                                                    "hw:out {}",
                                                                    port + 1
                                                                ))
                                                                .on_toggle({
                                                                    let port = *port;
                                                                    move |enabled| {
                                                                        Message::ExportHwOutPortToggled(
                                                                            port, enabled,
                                                                        )
                                                                    }
                                                                })
                                                                .into()
                                                            })
                                                            .collect::<Vec<
                                                                maolan_widgets::iced::Element<'_, Message>,
                                                            >>(),
                                                    )
                                                    .spacing(6)
                                                    .width(Length::FillPortion(1))
                                                    .into()
                                                })
                                                .collect::<Vec<maolan_widgets::iced::Element<'_, Message>>>(),
                                        )
                                        .spacing(24)
                                        .width(Length::Fill))
                                    }
                                ]
                                .spacing(8),
                            )
                        } else {
                            container(
                                column![
                                    text("Tracks to export as stems:"),
                                    if stem_tracks.is_empty() {
                                        maolan_widgets::iced::Element::from(text(
                                            "No tracks in this session.",
                                        ))
                                    } else {
                                        maolan_widgets::iced::Element::from(
                                            column(
                                                stem_tracks
                                                    .iter()
                                                    .map(|(name, muted, depth, is_folder)| {
                                                        let mut label = String::new();
                                                        if *is_folder {
                                                            label.push_str("▼ ");
                                                        }
                                                        label.push_str(name);
                                                        if *muted {
                                                            label.push_str(" (muted)");
                                                        }
                                                        let entry: maolan_widgets::iced::Element<
                                                            '_,
                                                            Message,
                                                        > = checkbox(
                                                            self.transfer
                                                                .export_stem_track_selection
                                                                .contains(name),
                                                        )
                                                        .label(label)
                                                        .on_toggle({
                                                            let name = name.clone();
                                                            move |enabled| {
                                                                Message::ExportStemTrackToggled(
                                                                    name.clone(),
                                                                    enabled,
                                                                )
                                                            }
                                                        })
                                                        .into();
                                                        if *depth == 0 {
                                                            entry
                                                        } else {
                                                            row![
                                                                maolan_widgets::iced::widget::Space::new()
                                                                    .width(Length::Fixed(
                                                                        18.0 * *depth as f32,
                                                                    )),
                                                                entry
                                                            ]
                                                            .into()
                                                        }
                                                    })
                                                    .collect::<Vec<
                                                        maolan_widgets::iced::Element<'_, Message>,
                                                    >>(),
                                            )
                                            .spacing(6),
                                        )
                                    },
                                    text(
                                        "Stem export writes one channel per track output port. Muted tracks are skipped."
                                    ),
                                ]
                                .spacing(8),
                            )
                        },
                        checkbox(self.transfer.export_realtime_fallback)
                            .label("Real-time fallback render")
                            .on_toggle(Message::ExportRealtimeFallbackToggled),
                        row![
                            checkbox(self.transfer.export_master_limiter)
                                .label("Master limiter")
                                .on_toggle(Message::ExportMasterLimiterToggled),
                            text("Ceiling (dBTP):"),
                            text_input("-1.0", &self.transfer.export_master_limiter_ceiling_input)
                                .on_input(Message::ExportMasterLimiterCeilingInput)
                                .width(Length::Fixed(110.0)),
                        ]
                        .spacing(10)
                        .align_y(maolan_widgets::iced::Alignment::Center),
                        checkbox(self.transfer.export_normalize)
                            .label("Normalize")
                            .on_toggle(Message::ExportNormalizeToggled),
                        if self.transfer.export_normalize {
                            container(
                                column![
                                    row![
                                        text("Mode:"),
                                        pick_list(
                                            EXPORT_NORMALIZE_MODE_ALL.to_vec(),
                                            Some(self.transfer.export_normalize_mode),
                                            Message::ExportNormalizeModeSelected
                                        )
                                        .placeholder("Choose mode")
                                        .width(Length::Fixed(180.0)),
                                    ]
                                    .spacing(10)
                                    .align_y(maolan_widgets::iced::Alignment::Center),
                                    if matches!(
                                        self.transfer.export_normalize_mode,
                                        ExportNormalizeMode::Peak
                                    ) {
                                        row![
                                            text("Target (dBFS):"),
                                            text_input("0.0", &self.transfer.export_normalize_dbfs_input)
                                                .on_input(Message::ExportNormalizeDbfsInput)
                                                .width(Length::Fixed(120.0)),
                                        ]
                                        .spacing(10)
                                        .align_y(maolan_widgets::iced::Alignment::Center)
                                    } else {
                                        row![
                                            text("Target (LUFS):"),
                                            text_input("-23.0", &self.transfer.export_normalize_lufs_input)
                                                .on_input(Message::ExportNormalizeLufsInput)
                                                .width(Length::Fixed(120.0)),
                                            text("TP ceiling (dBTP):"),
                                            text_input("-1.0", &self.transfer.export_normalize_dbtp_input)
                                                .on_input(Message::ExportNormalizeDbtpInput)
                                                .width(Length::Fixed(120.0)),
                                        ]
                                        .spacing(10)
                                        .align_y(maolan_widgets::iced::Alignment::Center)
                                    },
                                    if matches!(
                                        self.transfer.export_normalize_mode,
                                        ExportNormalizeMode::Loudness
                                    ) {
                                        checkbox(self.transfer.export_normalize_tp_limiter)
                                            .label("Use true-peak limiter")
                                            .on_toggle(Message::ExportNormalizeLimiterToggled)
                                    } else {
                                        checkbox(false).label("")
                                    }
                                ]
                                .spacing(8),
                            )
                        } else {
                            container(row![text("")])
                        },
                        row![
                            button("Export").on_press(Message::ExportSettingsConfirm),
                            button("Cancel")
                                .on_press(Message::Cancel)
                                .style(button::secondary),
                        ]
                        .spacing(10),
                        text("Use standard sample rates for broad compatibility."),
                    ]
                    .align_x(maolan_widgets::iced::Alignment::Start)
                    .spacing(12),
                )
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(|_theme| crate::style::app_background())
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(maolan_widgets::iced::Alignment::Center)
        .align_y(maolan_widgets::iced::Alignment::Center);

        column![
            body,
            container(last_message_status_text(&last_message))
                .width(Length::Fill)
                .padding([0, 20]),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    }
}
