use crate::{
    connections::colors::{
        audio_connection_color, audio_port_color, aux_port_color, midi_connection_color,
        midi_port_color, selected_connection_color,
    },
    connections::plugins::{Graph as PluginGraph, select_plugin_indices},
    connections::port_kind::{can_connect_kinds, should_highlight_port},
    connections::ports::hover_radius,
    connections::selection::{is_cubic_bezier_hit, select_connection_indices},
    consts::connections_plugins::{
        AUDIO_PORT_RADIUS, MIDI_HIT_RADIUS, PLUGIN_W, PORT_HIT_RADIUS, TRACK_IO_MARGIN_X,
        TRACK_IO_W,
    },
    message::{Message, TrackAutomationTarget},
    state::{
        Connecting, ConnectionViewSelection, HW_IN_ID, HW_OUT_ID, Hovering, IO_DELAY_ID,
        MIDI_HW_IN_ID, MIDI_HW_OUT_ID, Modulator, ModulatorTarget, MovingPlugin, MovingTrack,
        PluginConnecting, PluginControllerMenuState, PluginParameterInfo, ShownPluginController,
        State, StateData,
    },
    ui_timing::DOUBLE_CLICK,
};
use maolan_engine::{
    kind::Kind,
    message::{Action as EngineAction, ConnectableRef, PluginGraphNode, PluginGraphPlugin},
};
use maolan_widgets::iced::{
    Color, Point, Rectangle, Renderer, Theme,
    advanced::graphics::gradient,
    alignment::{Horizontal, Vertical},
    event::Event,
    mouse,
    widget::{
        canvas,
        canvas::{Action, Frame, Geometry, Path, Text},
    },
};
use std::time::Instant;

mod cursor_moved;
mod draw_connections;
mod draw_nodes;
mod graph_ports;
mod layout;
mod left_press;
mod left_release;
mod style;
#[cfg(test)]
mod tests;
mod track_ports;

pub struct Graph {
    state: State,
    focus: Option<String>,
    selected_modulator: Option<Modulator>,
}

#[derive(Debug, Default)]
pub struct GraphState {
    controller_drag: Option<ControllerDrag>,
    zoom_animation: super::zoom::Animation,
}

#[derive(Debug, Clone)]
struct ControllerDrag {
    track_name: String,
    instance_id: usize,
    param_id: u32,
    rect: Rectangle,
    min: f32,
    max: f32,
}

struct VisibleController<'a> {
    rect: Rectangle,
    plugin: &'a PluginGraphPlugin,
    controller: &'a ShownPluginController,
    param: Option<&'a PluginParameterInfo>,
}

#[derive(Clone, Copy)]
struct FolderPanelStyle {
    fill: Color,
    border: Color,
}

const FOLDER_HW_WIDTH: f32 = 70.0;
const CONTROLLER_MENU_ITEM_HEIGHT: f32 = 22.0;
const CONTROLLER_MENU_WIDTH: f32 = 220.0;
const CONTROLLER_BAR_HEIGHT: f32 = 12.0;

#[derive(Clone, Copy)]
enum TrackPortEdge {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone)]
struct PluginPortHit {
    node: PluginGraphNode,
    port: usize,
    is_input: bool,
    kind: Kind,
    pos: Point,
}

impl canvas::Program<Message> for Graph {
    type State = GraphState;

    fn update(
        &self,
        state: &mut Self::State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        if let Some(action) = state
            .zoom_animation
            .update(&self.state, event, bounds, cursor)
        {
            return Some(action);
        }
        let screen_cursor = cursor.position_in(bounds)?;
        let cursor_position = screen_cursor;
        let viewport = self.state.try_read().map_or(
            super::zoom::Viewport {
                scale: 1.0,
                center: Point::new(bounds.width / 2.0, bounds.height / 2.0),
                pan: maolan_widgets::iced::Vector::ZERO,
            },
            |data| super::zoom::Viewport::new(&data, bounds),
        );
        let zoom = viewport.scale;
        let cursor_position = viewport.world(cursor_position);
        let _hw_width = 70.0;
        let _midi_hw_box_h = 24.0;
        let _midi_hw_box_gap = 6.0;

        if let Ok(mut data) = self.state.try_write() {
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                    if self.effective_folder(&data).is_some() {
                        for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate().rev() {
                            let pos = Self::plugin_node_position(&data, plugin, idx, bounds);
                            let size = Self::plugin_box_size(plugin);
                            if Rectangle::new(pos, size).contains(cursor_position) {
                                let instance_id = plugin.instance_id;
                                let track_name =
                                    self.effective_track_root(&data).unwrap_or_default();
                                select_plugin_indices(
                                    &mut data.plugin_graph_selected_plugins,
                                    instance_id,
                                    false,
                                );
                                data.plugin_graph_selected_connections.clear();
                                data.connection_view_selection = ConnectionViewSelection::None;
                                return Some(
                                    Action::publish(Message::PluginGraphControllerMenuOpen {
                                        track_name,
                                        instance_id,
                                        position: cursor_position,
                                    })
                                    .and_capture(),
                                );
                            }
                        }
                    }
                    return Some(
                        Action::publish(Message::PluginGraphControllerMenuClose).and_capture(),
                    );
                }

                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                    return self.handle_left_press(
                        state,
                        &mut data,
                        cursor,
                        screen_cursor,
                        cursor_position,
                        bounds,
                        zoom,
                    );
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    return self.handle_left_release(
                        state,
                        &mut data,
                        screen_cursor,
                        cursor_position,
                        bounds,
                        zoom,
                    );
                }
                Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                    return self.handle_cursor_moved(
                        state,
                        &mut data,
                        cursor,
                        screen_cursor,
                        cursor_position,
                        bounds,
                        zoom,
                    );
                }
                _ => return None,
            };
        }
        None
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let viewport = self.state.try_read().map_or(
            super::zoom::Viewport {
                scale: 1.0,
                center: Point::new(bounds.width / 2.0, bounds.height / 2.0),
                pan: maolan_widgets::iced::Vector::ZERO,
            },
            |data| super::zoom::Viewport::new(&data, bounds),
        );
        let zoom = viewport.scale;
        let center = viewport.center;
        let _hw_width = 70.0;
        let _midi_hw_box_h = 24.0;
        let _midi_hw_box_gap = 6.0;
        let cursor_position = cursor
            .position_in(bounds)
            .map(|point| viewport.world(point));
        let rgb8 = |r: u8, g: u8, b: u8| Color::from_rgb8(r, g, b);
        let bg = rgb8(23, 31, 48);
        let _edge_panel = rgb8(27, 35, 54);
        let _edge_panel_border = rgb8(66, 78, 108);
        let _track_node_fill = rgb8(36, 45, 68);
        let _node_border = rgb8(78, 93, 130);
        let _node_hover = rgb8(106, 122, 158);
        let _node_selected = rgb8(123, 173, 240);
        let _bypass_fill = rgb8(96, 96, 96);
        let _bypass_border = rgb8(180, 180, 180);
        let midi_box_fill = rgb8(55, 90, 50);
        let midi_box_selected_fill = rgb8(84, 133, 72);
        let midi_box_border = rgb8(148, 215, 118);
        let _plugin_node_fill = midi_box_fill;
        let _plugin_node_border = midi_box_border;
        let _plugin_node_hover = midi_box_selected_fill;
        let _conn_audio = audio_connection_color();
        let _conn_midi = midi_connection_color();
        let _conn_selected = selected_connection_color();
        frame.fill(&Path::rectangle(Point::new(0.0, 0.0), bounds.size()), bg);
        super::zoom::draw_grid(&mut frame, bounds, viewport);
        frame.push_transform();
        frame.translate(viewport.pan);
        frame.translate(maolan_widgets::iced::Vector::new(center.x, center.y));
        frame.scale(zoom);
        frame.translate(maolan_widgets::iced::Vector::new(-center.x, -center.y));

        if let Ok(data) = self.state.try_read() {
            self.draw_connections(&data, &mut frame, bounds, cursor_position, viewport);
            self.draw_nodes(&data, &mut frame, bounds, cursor_position, viewport);
        }
        vec![frame.into_geometry()]
    }
}
