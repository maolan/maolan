use super::style::{draw_gradient_box, draw_true_gradient_box};
use super::*;

impl Graph {
    pub(super) fn draw_nodes(
        &self,
        data: &StateData,
        frame: &mut Frame,
        bounds: Rectangle,
        _cursor_position: Option<Point>,
        viewport: crate::connections::zoom::Viewport,
    ) {
        let rgb8 = |r: u8, g: u8, b: u8| Color::from_rgb8(r, g, b);
        let edge_panel = rgb8(27, 35, 54);
        let edge_panel_border = rgb8(66, 78, 108);
        let track_node_fill = rgb8(36, 45, 68);
        let node_border = rgb8(78, 93, 130);
        let node_hover = rgb8(106, 122, 158);
        let node_selected = rgb8(123, 173, 240);
        let bypass_fill = rgb8(96, 96, 96);
        let bypass_border = rgb8(180, 180, 180);
        let midi_box_fill = rgb8(55, 90, 50);
        let midi_box_selected_fill = rgb8(84, 133, 72);
        let midi_box_border = rgb8(148, 215, 118);
        let plugin_node_fill = midi_box_fill;
        let plugin_node_border = midi_box_border;
        let plugin_node_hover = midi_box_selected_fill;
        let _conn_audio = audio_connection_color();
        let _conn_midi = midi_connection_color();
        let _conn_selected = selected_connection_color();
        let hw_width = 70.0;
        let midi_hw_box_h = 24.0;
        let midi_hw_box_gap = 6.0;
        let _zoom = viewport.scale;
        let visible_names = self.visible_track_names(data);
        for track in data.tracks.iter() {
            if !visible_names.contains(&track.name) {
                continue;
            }
            let pos = track.position;
            let size = Self::track_box_size(track);
            let path = Path::rectangle(pos, size);
            draw_true_gradient_box(frame, pos, size, track_node_fill);

            let is_h = data.hovering == Some(Hovering::Track(track.name.clone()));
            let is_s = matches!(&data.connection_view_selection, ConnectionViewSelection::Tracks(set) if set.contains(&track.name));
            let (sc, sw) = if is_s {
                (node_selected, 2.5)
            } else if is_h {
                (node_hover, 1.4)
            } else {
                (node_border, 1.0)
            };
            frame.stroke(
                &path,
                canvas::Stroke::default().with_color(sc).with_width(sw),
            );

            let total_ins = track.primary_audio_ins() + track.midi.ins + track.return_count();
            for j in 0..total_ins {
                let point = Self::track_port_position(track, j, pos, size);
                let c = Self::track_port_color(track, j, true);
                let h_port = Hovering::Port {
                    track_idx: track.name.clone(),
                    port_idx: j,
                    is_input: true,
                };
                let h = data.hovering == Some(h_port.clone());

                let can_highlight_port = should_highlight_port(
                    h,
                    data.connecting.as_ref().map(|c| c.kind),
                    self.get_port_kind(data, &h_port).unwrap_or(Kind::Audio),
                );

                frame.fill(
                    &Path::circle(point, hover_radius(4.0, can_highlight_port)),
                    c,
                );
            }

            let total_outs = track.primary_audio_outs() + track.midi.outs + track.send_count();
            for j in 0..total_outs {
                let point = Self::track_output_port_position(track, j, pos, size);
                let c = Self::track_port_color(track, j, false);
                let h_port = Hovering::Port {
                    track_idx: track.name.clone(),
                    port_idx: j,
                    is_input: false,
                };
                let h = data.hovering == Some(h_port.clone());

                let can_highlight_port = should_highlight_port(
                    h,
                    data.connecting.as_ref().map(|c| c.kind),
                    self.get_port_kind(data, &h_port).unwrap_or(Kind::Audio),
                );

                frame.fill(
                    &Path::circle(point, hover_radius(4.0, can_highlight_port)),
                    c,
                );
            }

            frame.fill_text(Text {
                content: Self::trim_label_to_width(&track.name, size.width),
                position: Point::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0 - 8.0),
                color: Color::WHITE,
                size: 14.0.into(),
                align_x: Horizontal::Center.into(),
                align_y: Vertical::Center,
                ..Default::default()
            });
        }

        // Draw folder plugin nodes as equals in the same graph.
        if self.effective_folder(data).is_some() {
            let controller_track_name = self.effective_track_root(data).unwrap_or_default();
            for (idx, plugin) in data.plugin_graph_plugins.iter().enumerate() {
                let pos = Self::plugin_node_position(data, plugin, idx, bounds);
                let size = Self::plugin_box_size(plugin);
                let path = Path::rectangle(pos, size);
                if plugin.bypassed {
                    frame.fill(&path, bypass_fill);
                } else {
                    draw_true_gradient_box(frame, pos, size, plugin_node_fill);
                }

                let is_h = data.hovering
                    == Some(Hovering::Plugin {
                        instance_id: plugin.instance_id,
                    });
                let is_s = data
                    .plugin_graph_selected_plugins
                    .contains(&plugin.instance_id);
                let (sc, sw) = if is_s {
                    (
                        if plugin.bypassed {
                            bypass_border
                        } else {
                            node_selected
                        },
                        2.5,
                    )
                } else if is_h {
                    (plugin_node_hover, 1.4)
                } else if plugin.bypassed {
                    (bypass_border, 2.0)
                } else {
                    (plugin_node_border, 1.0)
                };
                frame.stroke(
                    &path,
                    canvas::Stroke::default().with_color(sc).with_width(sw),
                );

                let total_ins = plugin.audio_inputs + plugin.midi_inputs;
                for j in 0..total_ins {
                    let Some(point) = Self::plugin_port_position(plugin, pos, j, true) else {
                        continue;
                    };
                    let c = Self::plugin_port_color(plugin, j, true);
                    let h_port = Hovering::PluginPort {
                        instance_id: plugin.instance_id,
                        port_idx: j,
                        is_input: true,
                    };
                    let h = data.hovering == Some(h_port.clone());

                    let can_highlight_port = should_highlight_port(
                        h,
                        data.plugin_graph_connecting
                            .as_ref()
                            .map(|c| c.kind)
                            .or(data.connecting.as_ref().map(|c| c.kind)),
                        Self::plugin_port_kind(plugin, j, true),
                    );

                    frame.fill(
                        &Path::circle(point, hover_radius(4.0, can_highlight_port)),
                        c,
                    );
                }

                let total_outs = plugin.audio_outputs + plugin.midi_outputs;
                for j in 0..total_outs {
                    let Some(point) = Self::plugin_port_position(plugin, pos, j, false) else {
                        continue;
                    };
                    let c = Self::plugin_port_color(plugin, j, false);
                    let h_port = Hovering::PluginPort {
                        instance_id: plugin.instance_id,
                        port_idx: j,
                        is_input: false,
                    };
                    let h = data.hovering == Some(h_port.clone());

                    let can_highlight_port = should_highlight_port(
                        h,
                        data.plugin_graph_connecting
                            .as_ref()
                            .map(|c| c.kind)
                            .or(data.connecting.as_ref().map(|c| c.kind)),
                        Self::plugin_port_kind(plugin, j, false),
                    );

                    frame.fill(
                        &Path::circle(point, hover_radius(4.0, can_highlight_port)),
                        c,
                    );
                }

                frame.fill_text(Text {
                    content: Self::trim_label_to_width(&plugin.name, size.width),
                    position: Point::new(pos.x + size.width / 2.0, pos.y + size.height / 2.0 - 8.0),
                    color: Color::WHITE,
                    size: 12.0.into(),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });

                // Draw visible controller sliders below the plugin.
                for hit in Self::visible_controller_rects(data, &controller_track_name, plugin, pos)
                {
                    let (min, max) = Self::controller_range(hit.param, hit.controller);
                    let value = hit.controller.value.clamp(min, max);
                    let ratio = if max > min {
                        (value - min) / (max - min)
                    } else {
                        0.0
                    };
                    let fill_width = hit.rect.width * ratio;

                    let track_bg = Color::from_rgb(0.12, 0.15, 0.21);
                    let track_fill = Color::from_rgb(0.2, 0.65, 0.9);
                    let border_color = Color::from_rgb(0.12, 0.45, 0.7);

                    frame.fill(
                        &Path::rectangle(
                            Point::new(hit.rect.x, hit.rect.y),
                            maolan_widgets::iced::Size::new(hit.rect.width, hit.rect.height),
                        ),
                        track_bg,
                    );
                    if fill_width > 0.0 {
                        frame.fill(
                            &Path::rectangle(
                                Point::new(hit.rect.x, hit.rect.y),
                                maolan_widgets::iced::Size::new(fill_width, hit.rect.height),
                            ),
                            track_fill,
                        );
                    }
                    frame.stroke(
                        &Path::rectangle(
                            Point::new(hit.rect.x, hit.rect.y),
                            maolan_widgets::iced::Size::new(hit.rect.width, hit.rect.height),
                        ),
                        canvas::Stroke::default()
                            .with_color(border_color)
                            .with_width(1.0),
                    );
                    if fill_width > 0.0 && fill_width < hit.rect.width {
                        frame.fill(
                            &Path::rectangle(
                                Point::new(hit.rect.x + fill_width - 1.0, hit.rect.y),
                                maolan_widgets::iced::Size::new(2.0, hit.rect.height),
                            ),
                            Color::WHITE,
                        );
                    }
                    frame.fill_text(Text {
                        content: Self::trim_label_to_width(
                            &hit.controller.name,
                            hit.rect.width - 4.0,
                        ),
                        position: Point::new(
                            hit.rect.x + hit.rect.width / 2.0,
                            hit.rect.y + hit.rect.height / 2.0,
                        ),
                        color: Color::WHITE,
                        size: 9.0.into(),
                        align_x: Horizontal::Center.into(),
                        align_y: Vertical::Center,
                        ..Default::default()
                    });

                    if self.selected_modulator.is_some() {
                        let assigned = self.is_controller_assigned(
                            &controller_track_name,
                            hit.plugin,
                            hit.controller,
                            min,
                            max,
                        );
                        let highlight = Color {
                            r: 1.0,
                            g: 0.78,
                            b: 0.27,
                            a: if assigned { 0.25 } else { 0.08 },
                        };
                        let highlight_border = if assigned {
                            Color::from_rgb(1.0, 0.784, 0.275)
                        } else {
                            Color::from_rgb(0.706, 0.588, 0.314)
                        };
                        frame.fill(
                            &Path::rectangle(
                                Point::new(hit.rect.x, hit.rect.y),
                                maolan_widgets::iced::Size::new(hit.rect.width, hit.rect.height),
                            ),
                            highlight,
                        );
                        frame.stroke(
                            &Path::rectangle(
                                Point::new(hit.rect.x, hit.rect.y),
                                maolan_widgets::iced::Size::new(hit.rect.width, hit.rect.height),
                            ),
                            canvas::Stroke::default()
                                .with_color(highlight_border)
                                .with_width(if assigned { 2.0 } else { 1.5 }),
                        );
                    }
                }
            }
        }

        // Draw controller context menu on top of everything.
        if let Some(menu) = data.plugin_graph_controller_menu.as_ref() {
            let params = Self::controller_menu_params(data, &menu.track_name, menu.instance_id);
            let param_count = params.map(|p| p.len()).unwrap_or(0);
            let rect = Self::controller_menu_rect(menu, param_count, bounds);
            let menu_bg = Color::from_rgb(0.18, 0.22, 0.32);
            let menu_border = Color::from_rgb(0.45, 0.52, 0.7);
            let menu_hover = Color::from_rgb(0.28, 0.35, 0.5);
            frame.fill(
                &Path::rectangle(
                    Point::new(rect.x, rect.y),
                    maolan_widgets::iced::Size::new(rect.width, rect.height),
                ),
                menu_bg,
            );
            frame.stroke(
                &Path::rectangle(
                    Point::new(rect.x, rect.y),
                    maolan_widgets::iced::Size::new(rect.width, rect.height),
                ),
                canvas::Stroke::default()
                    .with_color(menu_border)
                    .with_width(1.0),
            );
            if let Some(params) = params {
                if params.is_empty() {
                    frame.fill_text(Text {
                        content: "No parameters".to_string(),
                        position: Point::new(
                            rect.x + rect.width / 2.0,
                            rect.y + CONTROLLER_MENU_ITEM_HEIGHT / 2.0,
                        ),
                        color: Color::from_rgb(0.7, 0.7, 0.7),
                        size: 12.0.into(),
                        align_x: Horizontal::Center.into(),
                        align_y: Vertical::Center,
                        ..Default::default()
                    });
                } else {
                    for (idx, param) in params.iter().enumerate() {
                        let item_y = rect.y + idx as f32 * CONTROLLER_MENU_ITEM_HEIGHT;
                        let item_rect = Rectangle::new(
                            Point::new(rect.x, item_y),
                            maolan_widgets::iced::Size::new(
                                rect.width,
                                CONTROLLER_MENU_ITEM_HEIGHT,
                            ),
                        );
                        let fill = if menu.hovered == Some(idx) {
                            menu_hover
                        } else {
                            menu_bg
                        };
                        frame.fill(
                            &Path::rectangle(
                                Point::new(item_rect.x, item_rect.y),
                                maolan_widgets::iced::Size::new(item_rect.width, item_rect.height),
                            ),
                            fill,
                        );
                        frame.fill_text(Text {
                            content: Self::trim_label_to_width(&param.name, rect.width - 12.0),
                            position: Point::new(
                                rect.x + 6.0,
                                item_y + CONTROLLER_MENU_ITEM_HEIGHT / 2.0,
                            ),
                            color: Color::WHITE,
                            size: 12.0.into(),
                            align_x: Horizontal::Left.into(),
                            align_y: Vertical::Center,
                            ..Default::default()
                        });
                    }
                }
            } else {
                frame.fill_text(Text {
                    content: "Loading...".to_string(),
                    position: Point::new(
                        rect.x + rect.width / 2.0,
                        rect.y + CONTROLLER_MENU_ITEM_HEIGHT / 2.0,
                    ),
                    color: Color::WHITE,
                    size: 12.0.into(),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });
            }
        }
        frame.pop_transform();
        if self.folder_track(data).is_some() {
            let panel_style = FolderPanelStyle {
                fill: edge_panel,
                border: edge_panel_border,
            };
            self.draw_folder_side_panel(frame, data, bounds, hw_width, true, panel_style);
            self.draw_folder_side_panel(frame, data, bounds, hw_width, false, panel_style);
        }

        if self.effective_folder(data).is_none()
            && let Some(hw_in) = &data.hw_in
        {
            let pos = Point::new(0.0, 0.0);
            let rect = Path::rectangle(
                pos,
                maolan_widgets::iced::Size::new(hw_width, bounds.height),
            );
            frame.fill(&rect, edge_panel);
            frame.stroke(
                &rect,
                canvas::Stroke::default()
                    .with_color(edge_panel_border)
                    .with_width(2.0),
            );
            frame.fill_text(Text {
                content: "hw:in".into(),
                position: Point::new(pos.x + hw_width / 2.0, pos.y + 20.0),
                color: Color::WHITE,
                align_x: Horizontal::Center.into(),
                ..Default::default()
            });
            for j in 0..hw_in.channels {
                let py = pos.y
                    + 50.0
                    + ((bounds.height - 60.0) / (hw_in.channels + 1) as f32) * (j + 1) as f32;
                frame.fill_text(Text {
                    content: format!("{}", j + 1),
                    position: Point::new(pos.x + hw_width - 10.0, py),
                    color: Color::from_rgb(0.65, 0.72, 0.84),
                    size: 10.0.into(),
                    align_x: Horizontal::Right.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });
                let h_port = Hovering::Port {
                    track_idx: HW_IN_ID.to_string(),
                    port_idx: j,
                    is_input: false,
                };
                let h = data.hovering == Some(h_port.clone());

                let can_highlight_port = should_highlight_port(
                    h,
                    data.connecting.as_ref().map(|c| c.kind),
                    self.get_port_kind(data, &h_port).unwrap_or(Kind::Audio),
                );

                frame.fill(
                    &Path::circle(
                        Point::new(pos.x + hw_width, py),
                        hover_radius(5.0, can_highlight_port),
                    ),
                    audio_port_color(),
                );
            }
        }

        if self.effective_folder(data).is_none()
            && let Some(hw_out) = &data.hw_out
        {
            let pos = Point::new(bounds.width - hw_width, 0.0);
            let rect = Path::rectangle(
                pos,
                maolan_widgets::iced::Size::new(hw_width, bounds.height),
            );
            frame.fill(&rect, edge_panel);
            frame.stroke(
                &rect,
                canvas::Stroke::default()
                    .with_color(edge_panel_border)
                    .with_width(2.0),
            );
            frame.fill_text(Text {
                content: "hw:out".into(),
                position: Point::new(pos.x + hw_width / 2.0, pos.y + 20.0),
                color: Color::WHITE,
                align_x: Horizontal::Center.into(),
                ..Default::default()
            });
            for j in 0..hw_out.channels {
                let py = pos.y
                    + 50.0
                    + ((bounds.height - 60.0) / (hw_out.channels + 1) as f32) * (j + 1) as f32;
                frame.fill_text(Text {
                    content: format!("{}", j + 1),
                    position: Point::new(pos.x + 10.0, py),
                    color: Color::from_rgb(0.65, 0.72, 0.84),
                    size: 10.0.into(),
                    align_x: Horizontal::Left.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });
                let h_port = Hovering::Port {
                    track_idx: HW_OUT_ID.to_string(),
                    port_idx: j,
                    is_input: true,
                };
                let h = data.hovering == Some(h_port.clone());

                let can_highlight_port = should_highlight_port(
                    h,
                    data.connecting.as_ref().map(|c| c.kind),
                    self.get_port_kind(data, &h_port).unwrap_or(Kind::Audio),
                );

                frame.fill(
                    &Path::circle(Point::new(pos.x, py), hover_radius(5.0, can_highlight_port)),
                    audio_port_color(),
                );
            }
        }

        if self.effective_folder(data).is_none() {
            for (j, device) in data.opened_midi_in_hw.iter().enumerate() {
                let label = Self::midi_device_label(data, device);
                let default_rect =
                    Self::default_midi_in_rect(j, &label, midi_hw_box_h, midi_hw_box_gap);
                let pos = data
                    .midi_hw_in_positions
                    .get(device)
                    .copied()
                    .unwrap_or(Point::new(default_rect.x, default_rect.y));
                let selected_id = format!("{MIDI_HW_IN_ID}:{device}");
                let is_selected = data
                    .moving_track
                    .as_ref()
                    .is_some_and(|mt| mt.track_idx == selected_id);
                let rect = Path::rectangle(
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                );
                let fill_color = if is_selected {
                    midi_box_selected_fill
                } else {
                    midi_box_fill
                };
                let stroke_color = if is_selected {
                    midi_port_color()
                } else {
                    midi_box_border
                };
                draw_gradient_box(
                    frame,
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                    fill_color,
                );
                frame.stroke(
                    &rect,
                    canvas::Stroke::default()
                        .with_color(stroke_color)
                        .with_width(2.0),
                );
                frame.fill_text(Text {
                    content: label,
                    position: Point::new(
                        pos.x + default_rect.width / 2.0,
                        pos.y + default_rect.height / 2.0,
                    ),
                    color: Color::WHITE,
                    size: 11.0.into(),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });
                frame.fill(
                    &Path::circle(
                        Point::new(
                            pos.x + default_rect.width,
                            pos.y + default_rect.height / 2.0,
                        ),
                        hover_radius(
                            5.0,
                            should_highlight_port(
                                data.hovering
                                    == Some(Hovering::Port {
                                        track_idx: selected_id.clone(),
                                        port_idx: 0,
                                        is_input: false,
                                    }),
                                data.connecting.as_ref().map(|c| c.kind),
                                Kind::MIDI,
                            ),
                        ),
                    ),
                    midi_port_color(),
                );
            }

            for (j, device) in data.opened_midi_out_hw.iter().enumerate() {
                let label = Self::midi_device_label(data, device);
                let default_rect = Self::default_midi_out_rect(
                    j,
                    &label,
                    bounds,
                    hw_width,
                    midi_hw_box_h,
                    midi_hw_box_gap,
                );
                let pos = data
                    .midi_hw_out_positions
                    .get(device)
                    .copied()
                    .unwrap_or(Point::new(default_rect.x, default_rect.y));
                let selected_id = format!("{MIDI_HW_OUT_ID}:{device}");
                let is_selected = data
                    .moving_track
                    .as_ref()
                    .is_some_and(|mt| mt.track_idx == selected_id);
                let rect = Path::rectangle(
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                );
                let fill_color = if is_selected {
                    midi_box_selected_fill
                } else {
                    midi_box_fill
                };
                let stroke_color = if is_selected {
                    midi_port_color()
                } else {
                    midi_box_border
                };
                draw_gradient_box(
                    frame,
                    pos,
                    maolan_widgets::iced::Size::new(default_rect.width, default_rect.height),
                    fill_color,
                );
                frame.stroke(
                    &rect,
                    canvas::Stroke::default()
                        .with_color(stroke_color)
                        .with_width(2.0),
                );
                frame.fill_text(Text {
                    content: label,
                    position: Point::new(
                        pos.x + default_rect.width / 2.0,
                        pos.y + default_rect.height / 2.0,
                    ),
                    color: Color::WHITE,
                    size: 11.0.into(),
                    align_x: Horizontal::Center.into(),
                    align_y: Vertical::Center,
                    ..Default::default()
                });
                frame.fill(
                    &Path::circle(
                        Point::new(pos.x, pos.y + default_rect.height / 2.0),
                        hover_radius(
                            5.0,
                            should_highlight_port(
                                data.hovering
                                    == Some(Hovering::Port {
                                        track_idx: selected_id.clone(),
                                        port_idx: 0,
                                        is_input: true,
                                    }),
                                data.connecting.as_ref().map(|c| c.kind),
                                Kind::MIDI,
                            ),
                        ),
                    ),
                    midi_port_color(),
                );
            }
        }
    }
}
