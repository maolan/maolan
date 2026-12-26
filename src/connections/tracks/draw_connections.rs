use super::*;

impl Graph {
    pub(super) fn draw_connections(
        &self,
        data: &StateData,
        frame: &mut Frame,
        bounds: Rectangle,
        cursor_position: Option<Point>,
        viewport: crate::connections::zoom::Viewport,
    ) {
        let rgb8 = |r: u8, g: u8, b: u8| Color::from_rgb8(r, g, b);
        let edge_panel = rgb8(27, 35, 54);
        let edge_panel_border = rgb8(66, 78, 108);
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
        let conn_audio = audio_connection_color();
        let conn_midi = midi_connection_color();
        let conn_selected = selected_connection_color();
        let hw_width = 70.0;
        let midi_hw_box_h = 24.0;
        let midi_hw_box_gap = 6.0;
        let _zoom = viewport.scale;
        use crate::state::ConnectionViewSelection;

        let visible_names = self.visible_track_names(data);
        let folder_name_opt = self.effective_folder(data);
        for (idx, conn) in data.connections.iter().enumerate() {
            // In folder view, hide track-level connections that involve the folder
            // track itself; those are managed in the root connections view.
            let from_visible = if self.effective_folder(data).is_some() {
                Self::is_track_view_hw_node(&conn.from_track)
                    || visible_names.contains(&conn.from_track)
            } else {
                Self::is_hw_node(&conn.from_track)
                    || Self::is_iodelay_node(&conn.from_track)
                    || visible_names.contains(&conn.from_track)
            };
            let to_visible = if self.effective_folder(data).is_some() {
                Self::is_track_view_hw_node(&conn.to_track)
                    || visible_names.contains(&conn.to_track)
            } else {
                Self::is_hw_node(&conn.to_track)
                    || Self::is_iodelay_node(&conn.to_track)
                    || visible_names.contains(&conn.to_track)
            };
            if !from_visible || !to_visible {
                continue;
            }
            let start_track_option = data.tracks.iter().find(|t| t.name == conn.from_track);
            let end_track_option = data.tracks.iter().find(|t| t.name == conn.to_track);

            let start_is_folder = folder_name_opt.as_deref() == Some(conn.from_track.as_str());
            let end_is_folder = folder_name_opt.as_deref() == Some(conn.to_track.as_str());

            let start_point = if conn.from_track == HW_IN_ID
                || (self.effective_folder(data).is_some() && start_is_folder)
            {
                if let Some(folder) = self.folder_track(data) {
                    Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                        Self::folder_input_port_position(folder, conn.from_port, bounds, hw_width),
                    ))
                } else {
                    data.hw_in.as_ref().map(|hw_in| {
                        let py = 50.0
                            + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32)
                                * (conn.from_port + 1) as f32;
                        crate::connections::zoom::Viewport::new(data, bounds)
                            .world(Point::new(hw_width, py))
                    })
                }
            } else if let Some(device) = conn.from_track.strip_prefix(&format!("{MIDI_HW_IN_ID}:"))
            {
                data.opened_midi_in_hw
                    .iter()
                    .position(|d| d == device)
                    .map(|idx| {
                        crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::midi_hw_in_port_pos(
                                data,
                                device,
                                idx,
                                midi_hw_box_h,
                                midi_hw_box_gap,
                            ),
                        )
                    })
            } else if conn.from_track == IO_DELAY_ID {
                Self::iodelay_enabled(data).then(|| Self::iodelay_port_pos(data, bounds, false))
            } else {
                start_track_option.map(|t| {
                    let track_size = Self::track_box_size(t);
                    let port_idx = Self::connection_port_index(t, conn.kind, conn.from_port, false);
                    Self::track_output_port_position(t, port_idx, t.position, track_size)
                })
            };

            let end_point = if conn.to_track == HW_OUT_ID
                || (self.effective_folder(data).is_some() && end_is_folder)
            {
                if let Some(folder) = self.folder_track(data) {
                    Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                        Self::folder_output_port_position(folder, conn.to_port, bounds, hw_width),
                    ))
                } else {
                    data.hw_out.as_ref().map(|hw_out| {
                        let py = 50.0
                            + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32)
                                * (conn.to_port + 1) as f32;
                        crate::connections::zoom::Viewport::new(data, bounds)
                            .world(Point::new(bounds.width - hw_width, py))
                    })
                }
            } else if let Some(device) = conn.to_track.strip_prefix(&format!("{MIDI_HW_OUT_ID}:")) {
                data.opened_midi_out_hw
                    .iter()
                    .position(|d| d == device)
                    .map(|idx| {
                        crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::midi_hw_out_port_pos(
                                data,
                                device,
                                idx,
                                bounds,
                                hw_width,
                                midi_hw_box_h,
                                midi_hw_box_gap,
                            ),
                        )
                    })
            } else if let Some(measurement_id) = Self::iodelay_measurement_id(&conn.to_track) {
                (Self::iodelay_enabled(data)
                    && Self::iodelay_measurement_ids(data).contains(&measurement_id))
                .then(|| Self::iodelay_measurement_port_pos(data, bounds, measurement_id))
            } else {
                end_track_option.map(|t| {
                    let track_size = Self::track_box_size(t);
                    let port_idx = Self::connection_port_index(t, conn.kind, conn.to_port, true);
                    Self::track_port_position(t, port_idx, t.position, track_size)
                })
            };

            if let (Some(start), Some(end)) = (start_point, end_point) {
                let start_edge = if let Some(track) = start_track_option {
                    Self::track_port_edge(
                        track,
                        Self::connection_port_index(track, conn.kind, conn.from_port, false),
                        false,
                    )
                } else {
                    TrackPortEdge::Right
                };
                let end_edge = if let Some(track) = end_track_option {
                    Self::track_port_edge(
                        track,
                        Self::connection_port_index(track, conn.kind, conn.to_port, true),
                        true,
                    )
                } else {
                    TrackPortEdge::Left
                };
                let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                let path = Path::new(|p| {
                    p.move_to(start);
                    p.bezier_curve_to(c1, c2, end);
                });

                let is_selected = matches!(&data.connection_view_selection, ConnectionViewSelection::Connections(set) if set.contains(&idx));
                let is_hovered = cursor_position.is_some_and(|cursor| {
                    is_cubic_bezier_hit(start, c1, c2, end, cursor, 100, 12.0)
                });
                let (color, width) = if is_selected {
                    (conn_selected, 4.0)
                } else if is_hovered {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 3.0)
                } else {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 2.0)
                };
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(color)
                        .with_width(width),
                );
            }
        }

        // Draw folder plugin graph connections in the same canvas.
        if self.effective_folder(data).is_some() {
            for (idx, conn) in data.plugin_graph_connections.iter().enumerate() {
                let start = self.plugin_graph_node_port_position(
                    data,
                    &conn.from_node,
                    conn.from_port,
                    false,
                    bounds,
                    hw_width,
                );
                let end = self.plugin_graph_node_port_position(
                    data,
                    &conn.to_node,
                    conn.to_port,
                    true,
                    bounds,
                    hw_width,
                );
                let Some(start) = start else { continue };
                let Some(end) = end else { continue };

                let start_edge = Self::plugin_graph_node_edge(&conn.from_node, false);
                let end_edge = Self::plugin_graph_node_edge(&conn.to_node, true);
                let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                let path = Path::new(|p| {
                    p.move_to(start);
                    p.bezier_curve_to(c1, c2, end);
                });

                let is_selected = data.plugin_graph_selected_connections.contains(&idx);
                let is_hovered = cursor_position.is_some_and(|cursor| {
                    is_cubic_bezier_hit(start, c1, c2, end, cursor, 100, 12.0)
                });
                let (color, width) = if is_selected {
                    (conn_selected, 4.0)
                } else if is_hovered {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 3.0)
                } else {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 2.0)
                };
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(color)
                        .with_width(width),
                );
            }

            // Draw all connectable connections that involve a child track. This covers
            // child↔folder I/O wiring as well as child↔plugin routing.
            for (idx, conn) in data.connectable_connections.iter().enumerate() {
                let involves_child = matches!(conn.from, ConnectableRef::ChildTrack(_))
                    || matches!(conn.to, ConnectableRef::ChildTrack(_));
                if !involves_child {
                    continue;
                }
                let Some(start) = self.connectable_port_position(
                    data,
                    &conn.from,
                    conn.from_port,
                    false,
                    conn.kind,
                    bounds,
                ) else {
                    continue;
                };
                let Some(end) = self.connectable_port_position(
                    data,
                    &conn.to,
                    conn.to_port,
                    true,
                    conn.kind,
                    bounds,
                ) else {
                    continue;
                };
                let start_edge = Self::connectable_port_edge(&conn.from, false);
                let end_edge = Self::connectable_port_edge(&conn.to, true);
                let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                let path = Path::new(|p| {
                    p.move_to(start);
                    p.bezier_curve_to(c1, c2, end);
                });
                let is_selected = data
                    .plugin_graph_selected_connectable_connections
                    .contains(&idx);
                let is_hovered = cursor_position.is_some_and(|cursor| {
                    is_cubic_bezier_hit(start, c1, c2, end, cursor, 100, 12.0)
                });
                let (color, width) = if is_selected {
                    (conn_selected, 4.0)
                } else if is_hovered {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 3.0)
                } else {
                    let c = match conn.kind {
                        Kind::Audio => conn_audio,
                        Kind::MIDI => conn_midi,
                    };
                    (c, 2.0)
                };
                frame.stroke(
                    &path,
                    canvas::Stroke::default()
                        .with_color(color)
                        .with_width(width),
                );
            }
        }

        if let Some(conn) = &data.connecting {
            let start_track_option = data.tracks.iter().find(|t| t.name == conn.from_track);
            let folder_track = self.folder_track(data);

            let preview_count = if data.shift {
                if conn.from_track == HW_IN_ID {
                    if let Some(folder) = folder_track {
                        Self::folder_input_count(folder)
                            .saturating_sub(conn.from_port)
                            .max(1)
                    } else {
                        data.hw_in
                            .as_ref()
                            .map(|h| h.channels.saturating_sub(conn.from_port))
                            .unwrap_or(1)
                            .max(1)
                    }
                } else if conn.from_track == HW_OUT_ID {
                    if let Some(folder) = folder_track {
                        Self::folder_output_count(folder)
                            .saturating_sub(conn.from_port)
                            .max(1)
                    } else {
                        data.hw_out
                            .as_ref()
                            .map(|h| h.channels.saturating_sub(conn.from_port))
                            .unwrap_or(1)
                            .max(1)
                    }
                } else if conn.from_track.starts_with(MIDI_HW_IN_ID)
                    || conn.from_track.starts_with(MIDI_HW_OUT_ID)
                {
                    1usize.saturating_sub(conn.from_port).max(1)
                } else if let Some(t) = start_track_option {
                    let total = if conn.is_input {
                        t.primary_audio_ins() + t.midi.ins + t.return_count()
                    } else {
                        t.primary_audio_outs() + t.midi.outs + t.send_count()
                    };
                    (conn.from_port..total)
                        .take_while(|&p| Self::track_port_kind(t, p, conn.is_input) == conn.kind)
                        .count()
                        .max(1)
                } else {
                    1
                }
            } else {
                1
            };

            for offset in 0..preview_count {
                let from_port = conn.from_port + offset;
                let start_point = if conn.from_track == HW_IN_ID {
                    if let Some(folder) = folder_track {
                        Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::folder_input_port_position(folder, from_port, bounds, hw_width),
                        ))
                    } else {
                        data.hw_in.as_ref().map(|hw_in| {
                            let py = 50.0
                                + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32)
                                    * (from_port + 1) as f32;
                            crate::connections::zoom::Viewport::new(data, bounds)
                                .world(Point::new(hw_width, py))
                        })
                    }
                } else if conn.from_track == HW_OUT_ID {
                    if let Some(folder) = folder_track {
                        Some(crate::connections::zoom::Viewport::new(data, bounds).world(
                            Self::folder_output_port_position(folder, from_port, bounds, hw_width),
                        ))
                    } else {
                        data.hw_out.as_ref().map(|hw_out| {
                            let py = 50.0
                                + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32)
                                    * (from_port + 1) as f32;
                            crate::connections::zoom::Viewport::new(data, bounds)
                                .world(Point::new(bounds.width - hw_width, py))
                        })
                    }
                } else if let Some(device) =
                    conn.from_track.strip_prefix(&format!("{MIDI_HW_IN_ID}:"))
                {
                    data.opened_midi_in_hw
                        .iter()
                        .position(|d| d == device)
                        .map(|idx| {
                            crate::connections::zoom::Viewport::new(data, bounds).world(
                                Self::midi_hw_in_port_pos(
                                    data,
                                    device,
                                    idx,
                                    midi_hw_box_h,
                                    midi_hw_box_gap,
                                ),
                            )
                        })
                } else if let Some(device) =
                    conn.from_track.strip_prefix(&format!("{MIDI_HW_OUT_ID}:"))
                {
                    data.opened_midi_out_hw
                        .iter()
                        .position(|d| d == device)
                        .map(|idx| {
                            crate::connections::zoom::Viewport::new(data, bounds).world(
                                Self::midi_hw_out_port_pos(
                                    data,
                                    device,
                                    idx,
                                    bounds,
                                    hw_width,
                                    midi_hw_box_h,
                                    midi_hw_box_gap,
                                ),
                            )
                        })
                } else if conn.from_track == IO_DELAY_ID {
                    Self::iodelay_enabled(data)
                        .then(|| Self::iodelay_port_pos(data, bounds, conn.is_input))
                } else {
                    start_track_option.map(|t| {
                        let track_size = Self::track_box_size(t);
                        if conn.is_input {
                            Self::track_port_position(t, from_port, t.position, track_size)
                        } else {
                            Self::track_output_port_position(t, from_port, t.position, track_size)
                        }
                    })
                };

                if let Some(start) = start_point {
                    let end = conn.point;
                    let start_edge = if let Some(track) = start_track_option {
                        Self::track_port_edge(track, from_port, conn.is_input)
                    } else {
                        match conn.from_track.as_str() {
                            HW_IN_ID => TrackPortEdge::Right,
                            HW_OUT_ID => TrackPortEdge::Left,
                            _ if conn.from_track.starts_with(MIDI_HW_IN_ID) => TrackPortEdge::Right,
                            _ if conn.from_track.starts_with(MIDI_HW_OUT_ID) => TrackPortEdge::Left,
                            _ => {
                                if conn.is_input {
                                    TrackPortEdge::Left
                                } else {
                                    TrackPortEdge::Right
                                }
                            }
                        }
                    };
                    let end_edge = if conn.is_input {
                        TrackPortEdge::Right
                    } else {
                        TrackPortEdge::Left
                    };
                    let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                    frame.stroke(
                        &Path::new(|p| {
                            p.move_to(start);
                            p.bezier_curve_to(c1, c2, end);
                        }),
                        canvas::Stroke::default()
                            .with_color(Color::from_rgba(0.73, 0.84, 1.0, 0.6))
                            .with_width(2.0),
                    );
                }
            }
        }

        if let Some(connecting) = &data.plugin_graph_connecting {
            let preview_count = self.plugin_graph_preview_count(data, connecting);
            for offset in 0..preview_count {
                let from_port = connecting.from_port + offset;
                let start = self.plugin_graph_node_port_position(
                    data,
                    &connecting.from_node,
                    from_port,
                    connecting.is_input,
                    bounds,
                    hw_width,
                );
                if let Some(start) = start {
                    let end = connecting.point;
                    let start_edge =
                        Self::plugin_graph_node_edge(&connecting.from_node, connecting.is_input);
                    let end_edge = if connecting.is_input {
                        TrackPortEdge::Right
                    } else {
                        TrackPortEdge::Left
                    };
                    let (c1, c2) = Self::bezier_controls(start, start_edge, end, end_edge);
                    frame.stroke(
                        &Path::new(|p| {
                            p.move_to(start);
                            p.bezier_curve_to(c1, c2, end);
                        }),
                        canvas::Stroke::default()
                            .with_color(Color::from_rgba(0.73, 0.84, 1.0, 0.6))
                            .with_width(2.0),
                    );
                }
            }
        }

        if self.effective_folder(data).is_none() && Self::iodelay_enabled(data) {
            let mut boxes = vec![(
                None,
                "Generator".to_string(),
                Self::iodelay_box_rect(data, bounds, true),
            )];
            boxes.extend(Self::iodelay_measurement_ids(data).into_iter().map(|id| {
                (
                    Some(id),
                    format!("Measurement {}", id + 1),
                    Self::iodelay_measurement_box_rect(data, bounds, id),
                )
            }));
            for (measurement_id, title, rect) in boxes {
                let rect_path = Path::rectangle(
                    Point::new(rect.x, rect.y),
                    maolan_widgets::iced::Size::new(rect.width, rect.height),
                );
                frame.fill(&rect_path, edge_panel);
                frame.stroke(
                    &rect_path,
                    canvas::Stroke::default()
                        .with_color(edge_panel_border)
                        .with_width(2.0),
                );
                frame.fill_text(Text {
                    content: title,
                    position: Point::new(rect.center_x(), rect.y + 20.0),
                    color: Color::WHITE,
                    align_x: Horizontal::Center.into(),
                    ..Default::default()
                });
                if let Some(id) = measurement_id {
                    frame.fill_text(Text {
                        content: "Return input".into(),
                        position: Point::new(rect.center_x(), rect.y + 55.0),
                        color: Color::WHITE,
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        ..Default::default()
                    });
                    frame.fill_text(Text {
                        content: Self::iodelay_readout(data, id),
                        position: Point::new(rect.center_x(), rect.y + 78.0),
                        color: Color::WHITE,
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        ..Default::default()
                    });
                    let button = Self::iodelay_calibrate_rect(data, bounds, id);
                    frame.stroke(
                        &Path::rectangle(button.position(), button.size()),
                        canvas::Stroke::default().with_color(edge_panel_border),
                    );
                    frame.fill_text(Text {
                        content: "Calibrate latency".into(),
                        position: Point::new(button.center_x(), button.y + 3.0),
                        color: if Self::iodelay_can_calibrate(data, id) {
                            Color::WHITE
                        } else {
                            Color::from_rgb(0.5, 0.5, 0.5)
                        },
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        ..Default::default()
                    });
                    let hover = Hovering::Port {
                        track_idx: Self::iodelay_measurement_endpoint(id),
                        port_idx: 0,
                        is_input: true,
                    };
                    let can_highlight = data.hovering == Some(hover.clone())
                        || should_highlight_port(
                            false,
                            data.connecting.as_ref().map(|c| c.kind),
                            self.get_port_kind(data, &hover).unwrap_or(Kind::Audio),
                        );
                    frame.fill(
                        &Path::circle(
                            Self::iodelay_measurement_port_pos(data, bounds, id),
                            hover_radius(5.0, can_highlight),
                        ),
                        audio_port_color(),
                    );
                } else {
                    frame.fill_text(Text {
                        content: "Tone output".into(),
                        position: Point::new(rect.center_x(), rect.y + 65.0),
                        color: Color::WHITE,
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        ..Default::default()
                    });
                    let unit_button = Self::iodelay_unit_rect(data, bounds);
                    frame.stroke(
                        &Path::rectangle(unit_button.position(), unit_button.size()),
                        canvas::Stroke::default().with_color(edge_panel_border),
                    );
                    frame.fill_text(Text {
                        content: if Self::iodelay_uses_ms(data) {
                            "Units: ms".into()
                        } else {
                            "Units: samples".into()
                        },
                        position: Point::new(unit_button.center_x(), unit_button.y + 3.0),
                        color: Color::WHITE,
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        ..Default::default()
                    });
                    let hover = Hovering::Port {
                        track_idx: IO_DELAY_ID.to_string(),
                        port_idx: 0,
                        is_input: false,
                    };
                    let can_highlight = data.hovering == Some(hover.clone())
                        || should_highlight_port(
                            false,
                            data.connecting.as_ref().map(|c| c.kind),
                            self.get_port_kind(data, &hover).unwrap_or(Kind::Audio),
                        );
                    frame.fill(
                        &Path::circle(
                            Point::new(rect.x + rect.width, rect.y + rect.height / 2.0),
                            hover_radius(5.0, can_highlight),
                        ),
                        audio_port_color(),
                    );
                }
            }
        }
    }
}
