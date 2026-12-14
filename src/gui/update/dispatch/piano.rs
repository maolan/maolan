use super::*;

pub(super) enum PianoDispatch {
    Task(Task<Message>),
    Unhandled(Box<Message>),
}
mod basic;
mod controllers;
mod drum;
mod pitch_correction;
mod transforms;

impl Maolan {
    // Enqueue during update so rapid presses, pitch changes and releases reach
    // the engine in pointer-event order, even when its channel is full.
    pub(super) fn send_audition(&mut self, action: Action) -> Task<Message> {
        if let Some(sender) = &self.pending.audition_sender
            && !sender.is_closed()
        {
            return match sender.send(action) {
                Ok(()) => Task::none(),
                Err(_) => Task::done(Message::Response(Err("Audition channel closed".into()))),
            };
        }
        let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
        sender.send(action).expect("new receiver is open");
        self.pending.audition_sender = Some(sender);
        Task::perform(
            async move {
                while let Some(action) = receiver.recv().await {
                    CLIENT.send(EngineMessage::Request(action)).await?;
                }
                Ok(())
            },
            Message::SendMessageFinished,
        )
    }

    fn audition_note(&mut self, note: u8, velocity: u8, on: bool) -> Task<Message> {
        let track_name = {
            let mut state = self.state.write().expect("state lock poisoned");
            if on {
                let Some(track_name) = state.piano.as_ref().map(|p| p.track_idx.clone()) else {
                    return Task::none();
                };
                let key = (track_name.clone(), note);
                if !state.piano_audition_notes.contains(&key) {
                    state.piano_audition_notes.push(key);
                }
                track_name
            } else {
                let Some(index) = state
                    .piano_audition_notes
                    .iter()
                    .position(|(_, active_note)| *active_note == note)
                else {
                    return Task::none();
                };
                state.piano_audition_notes.remove(index).0
            }
        };
        self.send_audition(Action::PianoKey {
            track_name,
            note,
            velocity: if on { velocity } else { 0 },
            on,
        })
    }

    fn set_drag_audition_note(&mut self, next: Option<(u8, u8)>) -> Task<Message> {
        let previous = {
            let mut state = self.state.write().expect("state lock poisoned");
            let previous = state.piano_drag_audition_note;
            if previous == next.map(|(note, _)| note) {
                return Task::none();
            }
            state.piano_drag_audition_note = next.map(|(note, _)| note);
            previous
        };
        let mut tasks = Vec::new();
        if let Some(note) = previous {
            tasks.push(self.audition_note(note, 0, false));
        }
        if let Some((note, velocity)) = next {
            tasks.push(self.audition_note(note, velocity, true));
        }
        Task::batch(tasks)
    }

    pub(super) fn handle_piano_message(&mut self, message: Message) -> Task<Message> {
        let message = match self.handle_basic(message) {
            PianoDispatch::Task(task) => return task,
            PianoDispatch::Unhandled(message) => *message,
        };
        let message = match self.handle_pitch_correction(message) {
            PianoDispatch::Task(task) => return task,
            PianoDispatch::Unhandled(message) => *message,
        };
        let message = match self.handle_controllers(message) {
            PianoDispatch::Task(task) => return task,
            PianoDispatch::Unhandled(message) => *message,
        };
        let message = match self.handle_drum(message) {
            PianoDispatch::Task(task) => return task,
            PianoDispatch::Unhandled(message) => *message,
        };
        let message = match self.handle_transforms(message) {
            PianoDispatch::Task(task) => return task,
            PianoDispatch::Unhandled(message) => *message,
        };
        self.update_children(&message);
        Task::none()
    }
}
