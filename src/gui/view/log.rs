use super::{LogHighlight, LogHighlightSettings, Maolan};
use crate::message::Message;
use maolan_widgets::iced::{
    Border, Color, Length, Theme,
    advanced::text::{Highlighter, highlighter},
    widget::{Stack, button, column, container, mouse_area, row, text, text_editor},
};
use std::ops::Range;

struct LogHighlighter {
    settings: LogHighlightSettings,
    current_line: usize,
}

impl Highlighter for LogHighlighter {
    type Settings = LogHighlightSettings;
    type Highlight = LogHighlight;
    type Iterator<'a> = std::vec::IntoIter<(Range<usize>, Self::Highlight)>;

    fn new(settings: &Self::Settings) -> Self {
        Self {
            settings: settings.clone(),
            current_line: 0,
        }
    }

    fn update(&mut self, new_settings: &Self::Settings) {
        self.settings = new_settings.clone();
        self.current_line = 0;
    }

    fn change_line(&mut self, line: usize) {
        self.current_line = line;
    }

    fn highlight_line(&mut self, _line: &str) -> Self::Iterator<'_> {
        let highlights = self
            .settings
            .lines
            .get(self.current_line)
            .cloned()
            .unwrap_or_default();
        self.current_line = self.current_line.saturating_add(1);
        highlights.into_iter()
    }

    fn current_line(&self) -> usize {
        self.current_line
    }
}

fn log_highlight_format(
    highlight: &LogHighlight,
    _theme: &Theme,
) -> highlighter::Format<maolan_widgets::iced::Font> {
    highlighter::Format {
        color: Some(highlight.color),
        font: None,
    }
}

impl Maolan {
    pub(super) fn log_window(&self) -> maolan_widgets::iced::Element<'_, Message> {
        container(
            column![
                row![
                    text("Log").size(18),
                    button("Close").on_press(Message::ToggleLogVisibility),
                ]
                .spacing(12),
                text_editor(&self.ui.log_viewer_content)
                    .on_action(Message::LogViewAction)
                    .highlight_with::<LogHighlighter>(
                        self.ui.log_viewer_highlights.clone(),
                        log_highlight_format,
                    )
                    .height(Length::Fill),
            ]
            .spacing(12),
        )
        .padding(16)
        .width(Length::Fixed(560.0))
        .height(Length::Fixed(320.0))
        .style(|theme: &maolan_widgets::iced::Theme| {
            let palette = theme.extended_palette();
            maolan_widgets::iced::widget::container::Style {
                background: Some(maolan_widgets::iced::Background::Color(Color::from_rgba(
                    palette.background.strong.color.r,
                    palette.background.strong.color.g,
                    palette.background.strong.color.b,
                    0.97,
                ))),
                border: Border::default()
                    .rounded(8.0)
                    .width(1.0)
                    .color(Color::from_rgba(
                        palette.background.strong.text.r,
                        palette.background.strong.text.g,
                        palette.background.strong.text.b,
                        0.2,
                    )),
                text_color: Some(palette.background.strong.text),
                ..Default::default()
            }
        })
        .into()
    }

    pub(super) fn wrap_with_log_window<'a>(
        &'a self,
        content: maolan_widgets::iced::Element<'a, Message>,
    ) -> maolan_widgets::iced::Element<'a, Message> {
        if !self.ui.show_log_window && !self.transfer.export_in_progress {
            return content;
        }
        let mut layers = vec![content];
        if self.ui.show_log_window && !self.transfer.export_in_progress {
            let overlay = container(self.log_window())
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(24)
                .align_x(maolan_widgets::iced::alignment::Horizontal::Right)
                .align_y(maolan_widgets::iced::alignment::Vertical::Bottom);
            layers.push(overlay.into());
        }
        if self.transfer.export_in_progress {
            let blocker = container(button("Cancel").on_press(Message::Cancel))
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(maolan_widgets::iced::Background::Color(Color::from_rgba(
                        0.0, 0.0, 0.0, 0.3,
                    ))),
                    ..Default::default()
                });
            layers.push(
                mouse_area(blocker)
                    .on_press(Message::None)
                    .on_right_press(Message::None)
                    .on_middle_press(Message::None)
                    .on_scroll(|_| Message::None)
                    .into(),
            );
        }
        Stack::with_children(layers).into()
    }
}
