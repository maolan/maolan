use crate::{message::Message, state::State};
use maolan_engine::groove::{GrooveBase, GrooveSettings};
use maolan_widgets::iced::{
    Alignment, Element, Length,
    widget::{button, column, container, pick_list, row, slider, text},
};
use std::path::{Path, PathBuf};

pub(crate) fn global_grooves_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("maolan")
        .join("grooves")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct GrooveLibraryEntry {
    name: String,
    path: PathBuf,
    session: bool,
}

impl std::fmt::Display for GrooveLibraryEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{} ({})",
            self.name,
            if self.session { "session" } else { "global" }
        )
    }
}

fn groove_entries_in(dir: &Path, session: bool) -> Vec<GrooveLibraryEntry> {
    let mut entries = std::fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            (path.extension()?.to_str()?.eq_ignore_ascii_case("agr")).then(|| GrooveLibraryEntry {
                name: path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or("Groove")
                    .to_string(),
                path,
                session,
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    entries
}

fn available_grooves(session_dir: Option<&Path>) -> Vec<GrooveLibraryEntry> {
    let mut entries = session_dir
        .map(|dir| groove_entries_in(&dir.join("grooves"), true))
        .unwrap_or_default();
    entries.extend(groove_entries_in(&global_grooves_dir(), false));
    entries
}

pub(crate) fn copy_groove_library_to_session(
    global_dir: &Path,
    session_dir: &Path,
) -> std::io::Result<usize> {
    if !global_dir.is_dir() {
        return Ok(0);
    }
    let destination = session_dir.join("grooves");
    std::fs::create_dir_all(&destination)?;
    let mut copied = 0;
    for entry in std::fs::read_dir(global_dir)? {
        let source = entry?.path();
        if !source.is_file()
            || !source
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("agr"))
        {
            continue;
        }
        let Some(file_name) = source.file_name() else {
            continue;
        };
        std::fs::copy(&source, destination.join(file_name))?;
        copied += 1;
    }
    Ok(copied)
}

pub(crate) fn consolidate_grooves(session_dir: &Path) -> std::io::Result<usize> {
    copy_groove_library_to_session(&global_grooves_dir(), session_dir)
}

#[derive(Debug)]
pub struct ClipGrooveView {
    state: State,
    pub dialog: Option<crate::state::ClipGrooveDialog>,
    visible: bool,
}

impl ClipGrooveView {
    pub fn new(state: State) -> Self {
        Self {
            state,
            dialog: None,
            visible: false,
        }
    }

    pub fn open(&mut self, dialog: crate::state::ClipGrooveDialog) {
        self.dialog = Some(dialog);
        self.visible = true;
    }

    pub fn show(&mut self) {
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.dialog = None;
        self.visible = false;
    }

    pub fn is_open(&self) -> bool {
        self.visible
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

    fn selected_dialog(state: &crate::state::StateData) -> Option<crate::state::ClipGrooveDialog> {
        if state.view == crate::state::View::Session && state.selected_slots.len() == 1 {
            return state
                .selected_slots
                .iter()
                .next()
                .map(|(track_idx, scene_index)| crate::state::ClipGrooveDialog {
                    track_idx: track_idx.clone(),
                    clip_idx: 0,
                    kind: maolan_engine::kind::Kind::Audio,
                    scene_index: Some(*scene_index),
                });
        }
        if state.selected_clips.len() != 1 {
            return None;
        }
        state
            .selected_clips
            .iter()
            .next()
            .map(|clip| crate::state::ClipGrooveDialog {
                track_idx: clip.track_idx.clone(),
                clip_idx: clip.clip_idx,
                kind: clip.kind,
                scene_index: None,
            })
    }

    pub fn target_dialog(
        &self,
        state: &crate::state::StateData,
    ) -> Option<crate::state::ClipGrooveDialog> {
        self.dialog.clone().or_else(|| Self::selected_dialog(state))
    }

    fn library_picker(session_dir: Option<&Path>) -> Element<'static, Message> {
        pick_list(
            available_grooves(session_dir),
            None::<GrooveLibraryEntry>,
            |entry| Message::ClipGrooveLibrarySelected(entry.path),
        )
        .placeholder("Load groove template")
        .width(Length::Fill)
        .into()
    }

    pub fn view(&self, session_dir: Option<&Path>) -> Element<'_, Message> {
        let state = self.state.read().expect("state lock poisoned");
        let dialog = self.target_dialog(&state);
        let Some(dialog) = dialog else {
            return container(
                column![
                    text("Groove").size(16),
                    text("Select one clip to edit its groove."),
                    Self::library_picker(session_dir),
                    button("Close")
                        .on_press(Message::ClipGrooveClose)
                        .style(button::secondary),
                ]
                .spacing(12),
            )
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fixed(340.0))
            .height(Length::Fill)
            .into();
        };
        let target = if let Some(scene_index) = dialog.scene_index {
            state
                .session
                .slot(&dialog.track_idx, scene_index)
                .and_then(|slot| slot.clip.as_ref())
                .map(|clip| (clip.clip_id.clone(), clip.groove.clone()))
        } else {
            state
                .tracks
                .iter()
                .find(|track| track.name == dialog.track_idx)
                .and_then(|track| match dialog.kind {
                    maolan_engine::kind::Kind::Audio => track
                        .audio
                        .clips
                        .get(dialog.clip_idx)
                        .map(|clip| (clip.name.clone(), clip.groove.clone())),
                    maolan_engine::kind::Kind::MIDI => track
                        .midi
                        .clips
                        .get(dialog.clip_idx)
                        .map(|clip| (clip.name.clone(), clip.groove.clone())),
                })
        };
        let Some((name, groove)) = target else {
            return container("Clip not found").into();
        };
        let mut controls = column![
            text(format!("Groove: {name}")).size(16),
            text(if dialog.scene_index.is_some() {
                "Non-destructive timing for this Live slot"
            } else {
                "Non-destructive timing for this clip"
            })
            .size(12),
        ]
        .spacing(12);
        controls =
            controls.push(button("Import Ableton .agr…").on_press(Message::ClipGrooveImport));
        controls = controls.push(Self::library_picker(session_dir));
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
            controls = controls.push(Self::percent_slider(
                "Quantize",
                current.quantize,
                &current,
                |groove, value| groove.quantize = value,
            ));
            controls = controls.push(Self::percent_slider(
                "Timing",
                current.timing,
                &current,
                |groove, value| groove.timing = value,
            ));
            controls = controls.push(Self::percent_slider(
                "Random",
                current.random,
                &current,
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
            controls =
                controls.push(button("Disable groove").on_press(Message::ClipGrooveChanged(None)));
        } else {
            controls = controls.push(text("Import or select an .agr template to enable groove."));
        }
        controls = controls.push(
            button("Close")
                .on_press(Message::ClipGrooveClose)
                .style(button::secondary),
        );
        container(controls)
            .style(|_theme| crate::style::app_background())
            .padding(20)
            .width(Length::Fixed(340.0))
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groove_pane_can_open_without_a_selected_clip() {
        let mut view = ClipGrooveView::new(State::default());
        assert!(!view.is_open());

        view.show();

        assert!(view.is_open());
        assert!(view.dialog.is_none());

        view.close();
        assert!(!view.is_open());
    }

    #[test]
    fn groove_pane_follows_a_clip_selected_after_opening() {
        let state = State::default();
        assert!(ClipGrooveView::selected_dialog(&state.read().unwrap()).is_none());

        state
            .write()
            .unwrap()
            .selected_clips
            .insert(crate::state::ClipId {
                track_idx: "track".into(),
                clip_idx: 2,
                kind: maolan_engine::kind::Kind::Audio,
            });

        let dialog = ClipGrooveView::selected_dialog(&state.read().unwrap()).unwrap();
        assert_eq!(dialog.track_idx, "track");
        assert_eq!(dialog.clip_idx, 2);
    }

    #[test]
    fn groove_pane_targets_the_selected_live_slot() {
        let state = State::default();
        {
            let mut state = state.write().unwrap();
            state.view = crate::state::View::Session;
            state.selected_slots.insert(("track".into(), 3));
        }

        let dialog = ClipGrooveView::selected_dialog(&state.read().unwrap()).unwrap();
        assert_eq!(dialog.track_idx, "track");
        assert_eq!(dialog.scene_index, Some(3));
    }

    #[test]
    fn consolidation_copies_agr_files_to_the_session_library() {
        let root = std::env::temp_dir().join(format!(
            "maolan-groove-consolidation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let global = root.join("global");
        let session = root.join("session");
        std::fs::create_dir_all(&global).unwrap();
        std::fs::write(global.join("Swing.agr"), b"groove").unwrap();
        std::fs::write(global.join("notes.txt"), b"ignored").unwrap();

        let copied = copy_groove_library_to_session(&global, &session).unwrap();

        assert_eq!(copied, 1);
        assert_eq!(
            std::fs::read(session.join("grooves/Swing.agr")).unwrap(),
            b"groove"
        );
        assert!(!session.join("grooves/notes.txt").exists());
        let entries = groove_entries_in(&session.join("grooves"), true);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "Swing");
        assert!(entries[0].session);

        std::fs::remove_dir_all(root).unwrap();
    }
}
