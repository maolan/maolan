use crate::{
    consts::widget_piano::{NOTES_PER_OCTAVE, PITCH_MAX, WHITE_KEY_HEIGHT, WHITE_KEYS_PER_OCTAVE},
    message::{Message, PianoScale, PianoScaleRoot},
    state::State,
};
use maolan_widgets::iced::{
    Color, Event, Point, Rectangle, Renderer, Size, Theme, mouse,
    widget::canvas::{self, Action as CanvasAction, Frame, Geometry, Path, Program},
};
pub use maolan_widgets::piano::{note_color, octave_note_count};

type ScaleFilter = Option<(PianoScaleRoot, PianoScale)>;

#[derive(Debug)]
pub struct PianoRollInteraction {
    pub state: State,
    pub pixels_per_sample: f32,
}

impl PianoRollInteraction {
    pub fn new(state: State, pixels_per_sample: f32) -> Self {
        Self {
            state,
            pixels_per_sample,
        }
    }

    fn note_at_position(
        &self,
        position: Point,
        row_h: f32,
        pps: f32,
        notes: &[crate::state::PianoNote],
        scale_filter: ScaleFilter,
    ) -> Option<usize> {
        let rows = maolan_widgets::piano_roll::PitchRows::new(
            scale_filter.map(|(root, scale)| (root.semitone(), scale.intervals())),
        );
        for (idx, note) in notes.iter().enumerate() {
            if note.pitch > PITCH_MAX
                || scale_filter.is_some_and(|(root, scale)| !root.contains_pitch(note.pitch, scale))
            {
                continue;
            }
            let y_idx = rows.row(note.pitch).expect("visible pitch");
            let y = y_idx as f32 * row_h + 1.0;
            let x = note.start_sample as f32 * pps;
            let w = (note.length_samples as f32 * pps).max(2.0);
            let h = (row_h - 2.0).max(2.0);

            if position.x >= x && position.x <= x + w && position.y >= y && position.y <= y + h {
                return Some(idx);
            }
        }
        None
    }

    fn local_position(bounds: Rectangle, position: Point) -> Point {
        Point::new(position.x - bounds.x, position.y - bounds.y)
    }

    pub fn velocity_delta_from_scroll(delta: &mouse::ScrollDelta) -> i8 {
        let raw = match delta {
            mouse::ScrollDelta::Lines { y, .. } => *y,
            mouse::ScrollDelta::Pixels { y, .. } => *y / 16.0,
        };
        let mut steps = raw.round() as i32;
        if steps == 0 && raw.abs() > f32::EPSILON {
            steps = raw.signum() as i32;
        }
        steps.clamp(-24, 24) as i8
    }
}

#[derive(Default, Debug)]
pub struct PianoRollInteractionState {
    pub dragging_mode: DraggingMode,
    pub drag_start: Option<Point>,
    pub drag_current: Option<Point>,
    emulated_middle_click: bool,
}

#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub enum DraggingMode {
    #[default]
    None,
    SelectingRect,
    DraggingNotes,
    ResizingNote,
    CreatingNote,
}

impl Program<Message> for PianoRollInteraction {
    type State = PianoRollInteractionState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<CanvasAction<Message>> {
        let app_state = self.state.read().expect("state lock poisoned");
        let roll = app_state.piano.as_ref()?;

        let zoom_x = app_state.piano_zoom_x;
        let zoom_y = app_state.piano_zoom_y;
        let row_h = ((WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32)
            * zoom_y)
            .max(1.0);
        let pps = (self.pixels_per_sample * zoom_x).max(0.0001);
        let notes = &roll.notes;
        let scale_filter = app_state
            .piano_hide_out_of_scale
            .then_some((app_state.piano_scale_root, app_state.piano_scale));

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
                if !(cfg!(target_os = "macos") && app_state.control) =>
            {
                if let Some(position) = cursor.position_in(bounds) {
                    if let Some(note_idx) =
                        self.note_at_position(position, row_h, pps, notes, scale_filter)
                    {
                        state.emulated_middle_click = cfg!(target_os = "macos") && app_state.alt;
                        let note = notes.get(note_idx)?;
                        let note_x = note.start_sample as f32 * pps;
                        let note_w = (note.length_samples as f32 * pps).max(2.0);
                        let resize_handle_w = 6.0;
                        if position.x <= note_x + resize_handle_w {
                            state.drag_start = Some(position);
                            state.drag_current = Some(position);
                            state.dragging_mode = DraggingMode::ResizingNote;
                            return Some(
                                CanvasAction::publish(Message::PianoNoteResizeStart {
                                    note_index: note_idx,
                                    position,
                                    resize_start: true,
                                })
                                .and_capture(),
                            );
                        }
                        if position.x >= note_x + note_w - resize_handle_w {
                            state.drag_start = Some(position);
                            state.drag_current = Some(position);
                            state.dragging_mode = DraggingMode::ResizingNote;
                            return Some(
                                CanvasAction::publish(Message::PianoNoteResizeStart {
                                    note_index: note_idx,
                                    position,
                                    resize_start: false,
                                })
                                .and_capture(),
                            );
                        }
                        state.drag_start = Some(position);
                        state.drag_current = Some(position);
                        state.dragging_mode = DraggingMode::DraggingNotes;
                        return Some(
                            CanvasAction::publish(Message::PianoNoteClick {
                                note_index: note_idx,
                                position,
                            })
                            .and_capture(),
                        );
                    } else {
                        state.drag_start = Some(position);
                        state.drag_current = Some(position);
                        state.dragging_mode = DraggingMode::SelectingRect;
                        return Some(
                            CanvasAction::publish(Message::PianoSelectRectStart { position })
                                .and_capture(),
                        );
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(button))
                if *button == mouse::Button::Right
                    || (cfg!(target_os = "macos")
                        && *button == mouse::Button::Left
                        && app_state.control) =>
            {
                if let Some(position) = cursor.position_in(bounds) {
                    state.drag_start = Some(position);
                    state.drag_current = Some(position);
                    state.dragging_mode = DraggingMode::CreatingNote;
                    return Some(
                        CanvasAction::publish(Message::PianoCreateNoteStart {
                            position,
                            repeat: app_state.shift,
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if let Some(position) = cursor.position_in(bounds)
                    && let Some(note_idx) =
                        self.note_at_position(position, row_h, pps, notes, scale_filter)
                {
                    return Some(
                        CanvasAction::publish(Message::PianoDeleteNotes {
                            note_indices: vec![note_idx],
                        })
                        .and_capture(),
                    );
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if state.drag_start.is_some() {
                    // Scrollable translates the cursor into content coordinates.
                    let position =
                        Self::local_position(bounds, cursor.land().position().unwrap_or(*position));
                    state.drag_current = Some(position);
                    match state.dragging_mode {
                        DraggingMode::SelectingRect => {
                            return Some(CanvasAction::publish(Message::PianoSelectRectDrag {
                                position,
                            }));
                        }
                        DraggingMode::DraggingNotes => {
                            let note_index =
                                self.note_at_position(position, row_h, pps, notes, scale_filter);
                            return Some(CanvasAction::publish(Message::PianoNotesDrag {
                                position,
                                note_index,
                            }));
                        }
                        DraggingMode::ResizingNote => {
                            return Some(CanvasAction::publish(Message::PianoNoteResizeDrag {
                                position,
                            }));
                        }
                        DraggingMode::CreatingNote => {
                            return Some(CanvasAction::publish(Message::PianoCreateNoteDrag {
                                position,
                            }));
                        }
                        DraggingMode::None => {}
                    }
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(position) = cursor.position_in(bounds)
                    && let Some(note_idx) =
                        self.note_at_position(position, row_h, pps, notes, scale_filter)
                {
                    let velocity_delta = Self::velocity_delta_from_scroll(delta);
                    if velocity_delta != 0 {
                        return Some(
                            CanvasAction::publish(Message::PianoAdjustVelocity {
                                note_index: note_idx,
                                delta: velocity_delta,
                            })
                            .and_capture(),
                        );
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left))
                if state.drag_start.is_some() =>
            {
                let mode = state.dragging_mode;
                if state.emulated_middle_click
                    && matches!(
                        mode,
                        DraggingMode::DraggingNotes | DraggingMode::ResizingNote
                    )
                    && state
                        .drag_start
                        .zip(state.drag_current)
                        .is_some_and(|(start, current)| start.distance(current) < 3.0)
                    && let Some(position) = cursor.position_in(bounds)
                    && let Some(note_idx) =
                        self.note_at_position(position, row_h, pps, notes, scale_filter)
                {
                    state.drag_start = None;
                    state.drag_current = None;
                    state.dragging_mode = DraggingMode::None;
                    return Some(
                        CanvasAction::publish(Message::PianoDeleteNotes {
                            note_indices: vec![note_idx],
                        })
                        .and_capture(),
                    );
                }
                state.drag_start = None;
                state.dragging_mode = DraggingMode::None;

                match mode {
                    DraggingMode::SelectingRect => {
                        return Some(CanvasAction::publish(Message::PianoSelectRectEnd));
                    }
                    DraggingMode::DraggingNotes => {
                        return Some(CanvasAction::publish(Message::PianoNotesEndDrag));
                    }
                    DraggingMode::ResizingNote => {
                        return Some(CanvasAction::publish(Message::PianoNoteResizeEnd));
                    }
                    DraggingMode::CreatingNote => {
                        let position = cursor.position_in(bounds).unwrap_or_else(|| {
                            state
                                .drag_current
                                .or(state.drag_start)
                                .unwrap_or_else(|| Point::new(0.0, 0.0))
                        });
                        state.drag_current = None;
                        return Some(CanvasAction::publish(Message::PianoCreateNoteEnd {
                            position,
                        }));
                    }
                    DraggingMode::None => {}
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(button))
                if state.drag_start.is_some()
                    && (*button == mouse::Button::Right
                        || (cfg!(target_os = "macos")
                            && *button == mouse::Button::Left
                            && state.dragging_mode == DraggingMode::CreatingNote)) =>
            {
                let mode = state.dragging_mode;
                let release_position = cursor.position_in(bounds).unwrap_or_else(|| {
                    state
                        .drag_current
                        .or(state.drag_start)
                        .unwrap_or_else(|| Point::new(0.0, 0.0))
                });
                state.drag_start = None;
                state.drag_current = None;
                state.dragging_mode = DraggingMode::None;

                match mode {
                    DraggingMode::CreatingNote => {
                        return Some(CanvasAction::publish(Message::PianoCreateNoteEnd {
                            position: release_position,
                        }));
                    }
                    DraggingMode::None => {}
                    DraggingMode::SelectingRect
                    | DraggingMode::DraggingNotes
                    | DraggingMode::ResizingNote => {}
                }
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let app_state = self.state.read().expect("state lock poisoned");
        let Some(roll) = app_state.piano.as_ref() else {
            return vec![];
        };

        let zoom_x = app_state.piano_zoom_x;
        let zoom_y = app_state.piano_zoom_y;
        let scale_filter = app_state
            .piano_hide_out_of_scale
            .then_some((app_state.piano_scale_root, app_state.piano_scale));
        let rows = app_state.piano_pitch_rows();
        let hovered_notes: std::collections::HashSet<usize> =
            app_state.piano_drag_hovered_note.into_iter().collect();
        let selected_notes = if app_state.piano_drag_highlight_active {
            &hovered_notes
        } else {
            &app_state.piano_selected_notes
        };
        let selecting_rect = app_state.piano_selecting_rect;
        let dragging_notes = app_state.piano_dragging_notes.as_ref();
        let resizing_note = app_state.piano_resizing_note.as_ref();
        let creating_note = app_state.piano_creating_note;

        let row_h = ((WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32)
            * zoom_y)
            .max(1.0);
        let pps = (self.pixels_per_sample * zoom_x).max(0.0001);

        let mut frame = Frame::new(renderer, bounds.size());

        for &note_idx in selected_notes {
            if let Some(note) = roll.notes.get(note_idx) {
                if note.pitch > PITCH_MAX
                    || scale_filter
                        .is_some_and(|(root, scale)| !root.contains_pitch(note.pitch, scale))
                {
                    continue;
                }
                let y_idx = rows.row(note.pitch).expect("visible pitch");
                let y = y_idx as f32 * row_h + 1.0;
                let x = note.start_sample as f32 * pps;
                let w = (note.length_samples as f32 * pps).max(2.0);
                let h = (row_h - 2.0).max(2.0);

                let selection_rect = Rectangle {
                    x: x - 1.0,
                    y: y - 1.0,
                    width: w + 2.0,
                    height: h + 2.0,
                };

                let path = Path::rectangle(
                    Point::new(selection_rect.x, selection_rect.y),
                    Size::new(selection_rect.width, selection_rect.height),
                );
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(Color::from_rgb(0.9, 0.7, 0.3))
                        .with_width(2.0),
                );
            }
        }

        if let Some(dragging) = dragging_notes {
            let delta_x = dragging.current_point.x - dragging.start_point.x;
            let delta_y = dragging.current_point.y - dragging.start_point.y;

            for note in &dragging.original_notes {
                if note.pitch > PITCH_MAX
                    || scale_filter
                        .is_some_and(|(root, scale)| !root.contains_pitch(note.pitch, scale))
                {
                    continue;
                }
                let target_pitch = rows.shift(note.pitch, delta_y / row_h);
                let y = rows.row(target_pitch).expect("visible pitch") as f32 * row_h + 1.0;
                let x = note.start_sample as f32 * pps + delta_x;
                let w = (note.length_samples as f32 * pps).max(2.0);
                let h = (row_h - 2.0).max(2.0);

                let note_rect = Rectangle {
                    x,
                    y,
                    width: w,
                    height: h,
                };

                let path = Path::rectangle(
                    Point::new(note_rect.x, note_rect.y),
                    Size::new(note_rect.width, note_rect.height),
                );
                frame.fill(
                    &path,
                    Color {
                        r: 0.5,
                        g: 0.5,
                        b: 0.7,
                        a: 0.5,
                    },
                );
            }
        }

        if let Some((start, end)) = selecting_rect {
            let min_x = start.x.min(end.x);
            let min_y = start.y.min(end.y);
            let max_x = start.x.max(end.x);
            let max_y = start.y.max(end.y);

            let selection_rect = Rectangle {
                x: min_x,
                y: min_y,
                width: max_x - min_x,
                height: max_y - min_y,
            };

            let path = Path::rectangle(
                Point::new(selection_rect.x, selection_rect.y),
                Size::new(selection_rect.width, selection_rect.height),
            );
            frame.fill(
                &path,
                Color {
                    r: 0.3,
                    g: 0.5,
                    b: 0.8,
                    a: 0.2,
                },
            );
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(Color::from_rgb(0.4, 0.6, 0.9))
                    .with_width(1.5),
            );
        }

        if let Some(resizing) = resizing_note {
            let delta_x = resizing.current_point.x - resizing.start_point.x;
            let delta_samples = (delta_x / pps) as i64;
            let original = &resizing.original_note;
            let original_end = original
                .start_sample
                .saturating_add(original.length_samples)
                .max(1);
            let (preview_start, preview_len) = if resizing.resize_start {
                let max_start = original_end.saturating_sub(1) as i64;
                let new_start = (original.start_sample as i64 + delta_samples).clamp(0, max_start);
                let new_start = new_start as usize;
                (new_start, original_end.saturating_sub(new_start).max(1))
            } else {
                let min_end = original.start_sample.saturating_add(1) as i64;
                let new_end = (original_end as i64 + delta_samples).max(min_end) as usize;
                (
                    original.start_sample,
                    new_end.saturating_sub(original.start_sample).max(1),
                )
            };

            if original.pitch <= PITCH_MAX
                && scale_filter
                    .is_none_or(|(root, scale)| root.contains_pitch(original.pitch, scale))
            {
                let y_idx = rows.row(original.pitch).expect("visible pitch");
                let y = y_idx as f32 * row_h + 1.0;
                let x = preview_start as f32 * pps;
                let w = (preview_len as f32 * pps).max(2.0);
                let h = (row_h - 2.0).max(2.0);
                let path = Path::rectangle(Point::new(x, y), Size::new(w, h));
                frame.fill(
                    &path,
                    Color {
                        r: 0.95,
                        g: 0.8,
                        b: 0.4,
                        a: 0.35,
                    },
                );
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(Color::from_rgb(0.95, 0.8, 0.4))
                        .with_width(1.5),
                );
            }
        }

        if let Some(creating) = creating_note {
            let start = creating.start_point;
            let end = creating.current_point;
            let start_x = start.x.min(end.x).max(0.0);
            let end_x = start.x.max(end.x).max(0.0);
            let y_row = (start.y / row_h)
                .floor()
                .clamp(0.0, (rows.pitches().len() - 1) as f32);
            let y = y_row * row_h + 1.0;
            let h = (row_h - 2.0).max(2.0);
            let w = (end_x - start_x).max(2.0);

            let path = Path::rectangle(Point::new(start_x, y), Size::new(w, h));
            frame.fill(
                &path,
                Color {
                    r: 0.6,
                    g: 0.75,
                    b: 0.95,
                    a: 0.35,
                },
            );
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(Color::from_rgb(0.7, 0.85, 1.0))
                    .with_width(1.5),
            );
        }

        drop(app_state);
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use maolan_widgets::iced::widget::canvas::Program;
    use maolan_widgets::iced::{Point, Rectangle, Size, event, mouse};
    use std::sync::RwLock;
    use std::{collections::HashMap, sync::Arc};

    fn action_message(action: CanvasAction<Message>) -> (Option<Message>, event::Status) {
        let (message, _redraw, status) = action.into_inner();
        (message, status)
    }

    fn piano_state_with_note(note: crate::state::PianoNote) -> State {
        let state = Arc::new(RwLock::new(crate::state::StateData::default()));
        {
            let mut data = state.write().expect("state lock poisoned");
            data.piano_zoom_x = 1.0;
            data.piano_zoom_y = 1.0;
            data.piano = Some(crate::state::PianoData {
                track_idx: "Track".to_string(),
                clip_index: 0,
                clip_start_samples: 0,
                clip_length_samples: 256,
                notes: vec![note],
                controllers: Vec::new(),
                sysexes: Vec::new(),
                midnam_note_names: HashMap::new(),
            });
        }
        state
    }

    fn piano_state_without_notes() -> State {
        let state = Arc::new(RwLock::new(crate::state::StateData::default()));
        {
            let mut data = state.write().expect("state lock poisoned");
            data.piano_zoom_x = 1.0;
            data.piano_zoom_y = 1.0;
            data.piano = Some(crate::state::PianoData {
                track_idx: "Track".to_string(),
                clip_index: 0,
                clip_start_samples: 0,
                clip_length_samples: 256,
                notes: Vec::new(),
                controllers: Vec::new(),
                sysexes: Vec::new(),
                midnam_note_names: HashMap::new(),
            });
        }
        state
    }

    #[test]
    fn filtered_hit_testing_uses_collapsed_rows_and_original_indices() {
        let note = |pitch| crate::state::PianoNote {
            start_sample: 10,
            length_samples: 20,
            pitch,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let interaction = PianoRollInteraction::new(piano_state_with_note(note(60)), 1.0);
        let notes = vec![note(61), note(60), note(62)];
        let rows =
            maolan_widgets::piano_roll::PitchRows::new(Some((0, PianoScale::Major.intervals())));
        for (index, pitch) in [(1, 60), (2, 62)] {
            let position = Point::new(20.0, rows.row(pitch).unwrap() as f32 * 10.0 + 2.0);
            assert_eq!(
                interaction.note_at_position(
                    position,
                    10.0,
                    1.0,
                    &notes,
                    Some((PianoScaleRoot::C, PianoScale::Major))
                ),
                Some(index)
            );
        }
    }

    #[test]
    fn piano_roll_update_clicking_note_edge_starts_resize() {
        let note = crate::state::PianoNote {
            start_sample: 10,
            length_samples: 20,
            pitch: 60,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let state = piano_state_with_note(note);
        let interaction = PianoRollInteraction::new(state, 1.0);
        let mut interaction_state = PianoRollInteractionState::default();
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0));
        let row_h =
            (WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32).max(1.0);
        let y = usize::from(PITCH_MAX.saturating_sub(60)) as f32 * row_h + 2.0;
        let cursor = mouse::Cursor::Available(Point::new(11.0, y));

        let action = interaction
            .update(
                &mut interaction_state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                cursor,
            )
            .expect("action");

        let (message, status) = action_message(action);
        match message {
            Some(Message::PianoNoteResizeStart {
                note_index,
                position,
                resize_start,
            }) => {
                assert_eq!(note_index, 0);
                assert_eq!(position, Point::new(11.0, y));
                assert!(resize_start);
            }
            other => panic!("unexpected message: {other:?}"),
        }
        assert_eq!(status, event::Status::Captured);
        assert_eq!(interaction_state.dragging_mode, DraggingMode::ResizingNote);
        assert_eq!(interaction_state.drag_start, Some(Point::new(11.0, y)));
    }

    #[test]
    fn piano_roll_hidden_note_does_not_capture_click() {
        let note = crate::state::PianoNote {
            start_sample: 10,
            length_samples: 20,
            pitch: 61,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let state = piano_state_with_note(note);
        state
            .write()
            .expect("state lock poisoned")
            .piano_hide_out_of_scale = true;
        let interaction = PianoRollInteraction::new(state, 1.0);
        let mut interaction_state = PianoRollInteractionState::default();
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0));
        let row_h =
            (WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32).max(1.0);
        let y = usize::from(PITCH_MAX.saturating_sub(61)) as f32 * row_h + 2.0;
        let position = Point::new(20.0, y);

        let action = interaction
            .update(
                &mut interaction_state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                bounds,
                mouse::Cursor::Available(position),
            )
            .expect("action");

        let (message, status) = action_message(action);
        assert!(matches!(
            message,
            Some(Message::PianoSelectRectStart { position: p }) if p == position
        ));
        assert_eq!(status, event::Status::Captured);
        assert_eq!(interaction_state.dragging_mode, DraggingMode::SelectingRect);
    }

    #[test]
    fn piano_roll_update_wheel_on_note_adjusts_velocity() {
        let note = crate::state::PianoNote {
            start_sample: 10,
            length_samples: 20,
            pitch: 60,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let state = piano_state_with_note(note);
        let interaction = PianoRollInteraction::new(state, 1.0);
        let mut interaction_state = PianoRollInteractionState::default();
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0));
        let row_h =
            (WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32).max(1.0);
        let y = usize::from(PITCH_MAX.saturating_sub(60)) as f32 * row_h + 2.0;
        let cursor = mouse::Cursor::Available(Point::new(20.0, y));

        let action = interaction
            .update(
                &mut interaction_state,
                &Event::Mouse(mouse::Event::WheelScrolled {
                    delta: mouse::ScrollDelta::Lines { x: 0.0, y: 1.0 },
                }),
                bounds,
                cursor,
            )
            .expect("action");

        let (message, status) = action_message(action);
        match message {
            Some(Message::PianoAdjustVelocity { note_index, delta }) => {
                assert_eq!(note_index, 0);
                assert_eq!(delta, 1);
            }
            other => panic!("unexpected message: {other:?}"),
        }
        assert_eq!(status, event::Status::Captured);
    }

    #[test]
    fn horizontal_note_drag_in_scrolled_roll_keeps_y() {
        let interaction = PianoRollInteraction::new(piano_state_without_notes(), 1.0);
        let mut state = PianoRollInteractionState {
            drag_start: Some(Point::new(10.0, 320.0)),
            dragging_mode: DraggingMode::DraggingNotes,
            ..Default::default()
        };
        let bounds = Rectangle::new(Point::new(5.0, 10.0), Size::new(400.0, 600.0));
        let drag = interaction
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(45.0, 30.0),
                }),
                bounds,
                mouse::Cursor::Available(Point::new(45.0, 330.0)),
            )
            .expect("drag action");
        assert!(
            matches!(action_message(drag).0, Some(Message::PianoNotesDrag { position, .. }) if position == Point::new(40.0, 320.0))
        );

        let leave = interaction
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(500.0, 700.0),
                }),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .expect("leave notes");
        assert!(matches!(
            action_message(leave).0,
            Some(Message::PianoNotesDrag {
                note_index: None,
                ..
            })
        ));
    }

    #[test]
    fn drag_over_note_reports_its_index() {
        let note = crate::state::PianoNote {
            start_sample: 10,
            length_samples: 20,
            pitch: 60,
            velocity: 100,
            channel: 0,
            mpe: Default::default(),
        };
        let interaction = PianoRollInteraction::new(piano_state_with_note(note), 1.0);
        let row_h =
            (WHITE_KEY_HEIGHT * WHITE_KEYS_PER_OCTAVE as f32 / NOTES_PER_OCTAVE as f32).max(1.0);
        let position = Point::new(
            20.0,
            usize::from(PITCH_MAX.saturating_sub(60)) as f32 * row_h + 2.0,
        );
        let mut state = PianoRollInteractionState {
            drag_start: Some(position),
            dragging_mode: DraggingMode::DraggingNotes,
            ..Default::default()
        };
        let action = interaction
            .update(
                &mut state,
                &Event::Mouse(mouse::Event::CursorMoved { position }),
                Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0)),
                mouse::Cursor::Available(position),
            )
            .expect("drag action");
        assert!(matches!(
            action_message(action).0,
            Some(Message::PianoNotesDrag {
                note_index: Some(0),
                ..
            })
        ));
    }

    #[test]
    fn piano_roll_right_drag_publishes_create_drag_when_cursor_unavailable() {
        let state = piano_state_without_notes();
        let interaction = PianoRollInteraction::new(state, 1.0);
        let mut interaction_state = PianoRollInteractionState::default();
        let bounds = Rectangle::new(Point::ORIGIN, Size::new(400.0, 600.0));
        let press_cursor = mouse::Cursor::Available(Point::new(10.0, 20.0));

        let press = interaction
            .update(
                &mut interaction_state,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
                bounds,
                press_cursor,
            )
            .expect("press action");

        let (message, status) = action_message(press);
        match message {
            Some(Message::PianoCreateNoteStart { position, repeat }) => {
                assert_eq!(position, Point::new(10.0, 20.0));
                assert!(!repeat);
            }
            other => panic!("unexpected message: {other:?}"),
        }
        assert_eq!(status, event::Status::Captured);

        let drag = interaction
            .update(
                &mut interaction_state,
                &Event::Mouse(mouse::Event::CursorMoved {
                    position: Point::new(40.0, 20.0),
                }),
                bounds,
                mouse::Cursor::Unavailable,
            )
            .expect("drag action");

        let (message, _status) = action_message(drag);
        match message {
            Some(Message::PianoCreateNoteDrag { position }) => {
                assert_eq!(position, Point::new(40.0, 20.0));
            }
            other => panic!("unexpected message: {other:?}"),
        }
    }
}
