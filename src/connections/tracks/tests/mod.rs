#[cfg(test)]
use super::*;
use maolan_widgets::iced::widget::canvas::Program;
use maolan_widgets::iced::{Point, Rectangle, Size, event, mouse};
use std::sync::Arc;
use std::sync::RwLock;

fn action_message(action: Action<Message>) -> (Option<Message>, event::Status) {
    let (message, _redraw, status) = action.into_inner();
    (message, status)
}

mod basic;
mod interactions;
mod iodelay;
