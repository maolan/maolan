use crate::{message::Message, state::State};
use maolan_engine::groove::{GrooveBase, GrooveSettings};
use maolan_widgets::iced::{
    Alignment, Element, Length,
    widget::{button, column, container, pick_list, row, slider, text},
};

#[derive(Debug)]
pub struct ClipGrooveView {
    state: State,
    pub dialog: Option<crate::state::ClipGrooveDialog>,
}

impl ClipGrooveView {
    pub fn new(state: State) -> Self {
        Self {
            state,
            dialog: None,
        }
    }

    pub fn open(&mut self, dialog: crate::state::ClipGrooveDialog) {
        self.dialog = Some(dialog);
    }

    pub fn close(&mut self) {
        self.dialog = None;
    }

    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    fn percent_slider(
        label: &'static str,
        value: f32,
        current: &GrooveSettings,
        update: impl Fn(&mut GrooveSettings, f32) + Copy + 'static,
    ) -> Element<'static, Message> {
        let current = current.clone();
        column![
            row![
                text(label).width(Length::Fixed(90.0)),
                text(format!("{value:.0}%"))
            ],
            slider(0.0..=100.0, value, move |value| {
                let mut groove = current.clone();
                update(&mut groove, value);
                Message::ClipGrooveChanged(Some(groove))
            }),
        ]
        .spacing(4)
        .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let Some(dialog) = &self.dialog else {
            return container("").into();
        };
        let clip = state
            .tracks
            .iter()
            .find(|track| track.name == dialog.track_idx)
            .and_then(|track| match dialog.kind {
                maolan_engine::kind::Kind::Audio => track
                    .audio
                    .clips
                    .get(dialog.clip_idx)
                    .map(|clip| (&clip.name, &clip.groove)),
                maolan_engine::kind::Kind::MIDI => track
                    .midi
                    .clips
                    .get(dialog.clip_idx)
                    .map(|clip| (&clip.name, &clip.groove)),
            });
        let Some((name, groove)) = clip else {
            return container("Clip not found").into();
        };
        let mut controls = column![
            text(format!("Groove: {name}")).size(16),
            text("Non-destructive timing for this clip").size(12),
        ]
        .spacing(12);
        controls =
            controls.push(button("Import Ableton .agr…").on_press(Message::ClipGrooveImport));
        if let Some(current) = groove {
            if let Some(template) = &current.template {
                controls = controls.push(text(format!("Template: {}", template.name)).size(13));
            }
            let base_groove = current.clone();
            controls = controls.push(
                row![
                    text("Base").width(Length::Fixed(90.0)),
                    pick_list(&GrooveBase::ALL[..], Some(current.base), move |base| {
                        let mut groove = base_groove.clone();
                        groove.base = base;
                        Message::ClipGrooveChanged(Some(groove))
                    },),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
            let swing_groove = current.clone();
            controls = controls.push(column![
                row![
                    text("Swing").width(Length::Fixed(90.0)),
                    text(format!("{:.0}", current.swing_percent)),
                ],
                slider(50.0..=99.0, current.swing_percent, move |value| {
                    let mut groove = swing_groove.clone();
                    groove.swing_percent = value;
                    Message::ClipGrooveChanged(Some(groove))
                }),
            ]);
            controls = controls.push(Self::percent_slider(
                "Quantize",
                current.quantize,
                current,
                |groove, value| groove.quantize = value,
            ));
            controls = controls.push(Self::percent_slider(
                "Timing",
                current.timing,
                current,
                |groove, value| groove.timing = value,
            ));
            controls = controls.push(Self::percent_slider(
                "Random",
                current.random,
                current,
                |groove, value| groove.random = value,
            ));
            let velocity_groove = current.clone();
            controls = controls.push(column![
                row![
                    text("Velocity").width(Length::Fixed(90.0)),
                    text(format!("{:.0}%", current.velocity))
                ],
                slider(-100.0..=100.0, current.velocity, move |value| {
                    let mut groove = velocity_groove.clone();
                    groove.velocity = value;
                    Message::ClipGrooveChanged(Some(groove))
                }),
            ]);
            controls = controls.push(
                row![
                    button("Disable groove").on_press(Message::ClipGrooveChanged(None)),
                    button("Reset to Swing 16ths 73")
                        .on_press(Message::ClipGrooveChanged(Some(GrooveSettings::default()))),
                ]
                .spacing(10),
            );
        } else {
            controls = controls.push(
                button("Enable Swing 16ths 73")
                    .on_press(Message::ClipGrooveChanged(Some(GrooveSettings::default()))),
            );
        }
        controls = controls.push(
            button("Close")
                .on_press(Message::ClipGrooveClose)
                .style(button::secondary),
        );
        container(controls)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }
}
