use super::*;

impl Graph {
    pub(super) fn draw_folder_side_panel(
        &self,
        frame: &mut canvas::Frame,
        data: &StateData,
        bounds: Rectangle,
        hw_width: f32,
        is_input: bool,
        style: FolderPanelStyle,
    ) {
        let Some(track) = self.folder_track(data) else {
            return;
        };
        let hovering = &data.hovering;
        let connecting_kind = data.connecting.as_ref().map(|c| c.kind);

        let count = if is_input {
            Self::folder_input_count(track)
        } else {
            Self::folder_output_count(track)
        };
        if count == 0 {
            return;
        }

        let pos = if is_input {
            Point::new(0.0, 0.0)
        } else {
            Point::new(bounds.width - hw_width, 0.0)
        };
        let rect = Path::rectangle(
            pos,
            maolan_widgets::iced::Size::new(hw_width, bounds.height),
        );
        frame.fill(&rect, style.fill);
        frame.stroke(
            &rect,
            canvas::Stroke::default()
                .with_color(style.border)
                .with_width(2.0),
        );

        frame.fill_text(canvas::Text {
            content: if is_input { "in".into() } else { "out".into() },
            position: Point::new(pos.x + hw_width / 2.0, pos.y + 20.0),
            color: Color::WHITE,
            align_x: Horizontal::Center.into(),
            ..Default::default()
        });

        for j in 0..count {
            let py = Self::folder_input_port_y(j, count, bounds.height);
            let port_pos = Point::new(if is_input { pos.x + hw_width } else { pos.x }, py);
            let track_idx = if is_input { HW_IN_ID } else { HW_OUT_ID };
            let h_port = Hovering::Port {
                track_idx: track_idx.to_string(),
                port_idx: j,
                is_input: !is_input,
            };
            let h = hovering.as_ref() == Some(&h_port);
            let kind = Self::track_port_kind(track, j, is_input);
            let can_highlight = should_highlight_port(h, connecting_kind, kind);

            frame.fill(
                &Path::circle(port_pos, hover_radius(5.0, can_highlight)),
                Self::track_port_color(track, j, is_input),
            );
        }
    }

    pub(super) fn track_port_to_engine_index(
        track: &crate::state::Track,
        flat_port: usize,
        is_input: bool,
    ) -> (Kind, usize) {
        let kind = Self::track_port_kind(track, flat_port, is_input);
        let engine_port = if kind == Kind::MIDI {
            flat_port
                - if is_input {
                    track.primary_audio_ins()
                } else {
                    track.primary_audio_outs()
                }
        } else if is_input {
            if flat_port < track.primary_audio_ins() {
                flat_port
            } else {
                track.primary_audio_ins() + (flat_port - track.primary_audio_ins() - track.midi.ins)
            }
        } else if flat_port < track.primary_audio_outs() {
            flat_port
        } else {
            track.primary_audio_outs() + (flat_port - track.primary_audio_outs() - track.midi.outs)
        };
        (kind, engine_port)
    }

    pub(super) fn track_port_edge(
        track: &crate::state::Track,
        flat_port: usize,
        is_input: bool,
    ) -> TrackPortEdge {
        let (kind, engine_port) = Self::track_port_to_engine_index(track, flat_port, is_input);
        match (is_input, kind) {
            (true, Kind::Audio) if engine_port >= track.primary_audio_ins() => TrackPortEdge::Top,
            (false, Kind::Audio) if engine_port >= track.primary_audio_outs() => {
                TrackPortEdge::Bottom
            }
            (true, _) => TrackPortEdge::Left,
            (false, _) => TrackPortEdge::Right,
        }
    }

    pub(super) fn track_port_position(
        track: &crate::state::Track,
        flat_port: usize,
        pos: Point,
        size: maolan_widgets::iced::Size,
    ) -> Point {
        let edge = Self::track_port_edge(track, flat_port, true);
        let (kind, engine_port) = Self::track_port_to_engine_index(track, flat_port, true);
        match edge {
            TrackPortEdge::Top => {
                let returns = track.return_count().max(1);
                let slot = engine_port.saturating_sub(track.primary_audio_ins());
                let px = pos.x + (size.width / (returns + 1) as f32) * (slot + 1) as f32;
                Point::new(px, pos.y)
            }
            _ => {
                let py = PluginGraph::edge_port_y(
                    pos.y,
                    size.height,
                    track.primary_audio_ins(),
                    track.midi.ins,
                    kind,
                    engine_port,
                )
                .unwrap_or(pos.y + size.height * 0.5);
                Point::new(pos.x, py)
            }
        }
    }

    pub(super) fn track_output_port_position(
        track: &crate::state::Track,
        flat_port: usize,
        pos: Point,
        size: maolan_widgets::iced::Size,
    ) -> Point {
        let edge = Self::track_port_edge(track, flat_port, false);
        let (kind, engine_port) = Self::track_port_to_engine_index(track, flat_port, false);
        match edge {
            TrackPortEdge::Bottom => {
                let sends = track.send_count().max(1);
                let slot = engine_port.saturating_sub(track.primary_audio_outs());
                let px = pos.x + (size.width / (sends + 1) as f32) * (slot + 1) as f32;
                Point::new(px, pos.y + size.height)
            }
            _ => {
                let py = PluginGraph::edge_port_y(
                    pos.y,
                    size.height,
                    track.primary_audio_outs(),
                    track.midi.outs,
                    kind,
                    engine_port,
                )
                .unwrap_or(pos.y + size.height * 0.5);
                Point::new(pos.x + size.width, py)
            }
        }
    }

    pub(super) fn port_edge_vector(edge: TrackPortEdge) -> (f32, f32) {
        match edge {
            TrackPortEdge::Left => (-1.0, 0.0),
            TrackPortEdge::Right => (1.0, 0.0),
            TrackPortEdge::Top => (0.0, -1.0),
            TrackPortEdge::Bottom => (0.0, 1.0),
        }
    }

    pub(super) fn bezier_controls(
        start: Point,
        start_edge: TrackPortEdge,
        end: Point,
        end_edge: TrackPortEdge,
    ) -> (Point, Point) {
        let dist = ((end.x - start.x).abs().max((end.y - start.y).abs()) * 0.5).max(28.0);
        let (sx, sy) = Self::port_edge_vector(start_edge);
        let (ex, ey) = Self::port_edge_vector(end_edge);
        (
            Point::new(start.x + sx * dist, start.y + sy * dist),
            Point::new(end.x + ex * dist, end.y + ey * dist),
        )
    }

    pub(super) fn track_port_color(
        track: &crate::state::Track,
        flat_port: usize,
        is_input: bool,
    ) -> Color {
        match Self::track_port_edge(track, flat_port, is_input) {
            TrackPortEdge::Top | TrackPortEdge::Bottom => aux_port_color(),
            TrackPortEdge::Left | TrackPortEdge::Right => {
                match Self::track_port_kind(track, flat_port, is_input) {
                    Kind::Audio => audio_port_color(),
                    Kind::MIDI => midi_port_color(),
                }
            }
        }
    }

    pub(super) fn default_midi_in_rect(
        index: usize,
        label: &str,
        box_h: f32,
        gap: f32,
    ) -> Rectangle {
        let box_w = Self::midi_box_width(label);
        Rectangle::new(
            Point::new(80.0, 10.0 + index as f32 * (box_h + gap)),
            maolan_widgets::iced::Size::new(box_w, box_h),
        )
    }

    pub(super) fn default_midi_out_rect(
        index: usize,
        label: &str,
        bounds: Rectangle,
        hw_width: f32,
        box_h: f32,
        gap: f32,
    ) -> Rectangle {
        let box_w = Self::midi_box_width(label);
        Rectangle::new(
            Point::new(
                bounds.width - hw_width - 10.0 - box_w,
                10.0 + index as f32 * (box_h + gap),
            ),
            maolan_widgets::iced::Size::new(box_w, box_h),
        )
    }

    pub(super) fn midi_hw_in_port_pos(
        data: &StateData,
        device: &str,
        index: usize,
        box_h: f32,
        gap: f32,
    ) -> Point {
        let label = Self::midi_device_label(data, device);
        let default_rect = Self::default_midi_in_rect(index, &label, box_h, gap);
        let pos = data
            .midi_hw_in_positions
            .get(device)
            .copied()
            .unwrap_or(Point::new(default_rect.x, default_rect.y));
        Point::new(
            pos.x + default_rect.width,
            pos.y + default_rect.height / 2.0,
        )
    }

    pub(super) fn midi_hw_out_port_pos(
        data: &StateData,
        device: &str,
        index: usize,
        bounds: Rectangle,
        hw_width: f32,
        box_h: f32,
        gap: f32,
    ) -> Point {
        let label = Self::midi_device_label(data, device);
        let default_rect = Self::default_midi_out_rect(index, &label, bounds, hw_width, box_h, gap);
        let pos = data
            .midi_hw_out_positions
            .get(device)
            .copied()
            .unwrap_or(Point::new(default_rect.x, default_rect.y));
        Point::new(pos.x, pos.y + default_rect.height / 2.0)
    }
}
