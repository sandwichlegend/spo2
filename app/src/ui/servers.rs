//! The Servers page: add, test, trust, install, configure markers, and remove SSH servers.

use rune::{Color, El, TextEdit, Tx, col, el, row, text, text_input};

use super::parts::{Mark, button, main_button, mark, note, section, toggle};
use super::skin::Skin;
use super::{Ui, icons};
use crate::config::{MarkerColor, MarkerIcon, ServerConfig};
use crate::fleet::{ServerSnapshot, ServerState};
use crate::frame::{degrees, memory_percent, percent};

pub fn page(ui: &Ui, skin: &Skin) -> El {
    let mut body = vec![add_section(ui, skin)];
    if ui.config.servers.is_empty() {
        body.push(section(
            skin,
            "servers-empty",
            "Servers",
            String::new(),
            vec![note(
                skin,
                "empty",
                "No servers added yet. Add an SSH alias or user@address above, or run spo2 servers add NAME.",
            )],
        ));
    } else {
        for server in &ui.config.servers {
            body.push(server_card(ui, skin, server, ui.fleet.server(&server.name)));
        }
    }
    col().key("servers").w_full().gap(skin.gap()).children(body)
}

fn input_box(skin: &Skin, key: impl Into<String>, field: El) -> El {
    let face = if skin.framed() {
        Color::WHITE
    } else if skin.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::WHITE
    };
    let border = if skin.classic_look() { Color::BLACK } else { skin.hairline };
    row()
        .key(key.into())
        .h(26.0)
        .px(8.0)
        .center_y()
        .radius(skin.corner().min(6.0))
        .fill(face)
        .border(1.0, border)
        .child(field.w_full())
}

fn add_section(ui: &Ui, skin: &Skin) -> El {
    let field = text_input(&ui.server_draft, skin.body())
        .key("server-input")
        .label("SSH alias or user@address")
        .single_line()
        .color(skin.text)
        .placeholder("SSH alias or user@address", skin.dim)
        .on_edit(|ui: &mut Ui| &mut ui.server_draft)
        .on_submit(|ui: &mut Ui, _: &mut Tx| ui.add_server_from_draft());
    let entry_row = row()
        .key("entry")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(input_box(skin, "input-box", field).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(main_button(skin, "add-server", "Add", |ui: &mut Ui, _: &mut Tx| {
            ui.add_server_from_draft();
        }));
    let mut rows = vec![entry_row];
    if let Some(err) = &ui.server_error {
        rows.push(text(err.clone()).key("add-error").w_full().wrap().font(skin.small()).color(skin.bad));
    }
    if !ui.fleet.suggestions.is_empty() {
        let mut pills = row().key("suggestions-list").w_full().flex_wrap().gap(6.0);
        for name in ui.fleet.suggestions.iter().take(12) {
            let target = name.clone();
            pills = pills.child(button(skin, format!("suggest-{name}"), name, move |ui: &mut Ui, _: &mut Tx| {
                ui.add_server(&target);
            }));
        }
        rows.push(note(skin, "suggestions-note", "From your SSH config (none are added automatically):"));
        rows.push(pills);
    }
    section(skin, "add-server-section", "Add a server", String::new(), rows)
}

fn server_card(ui: &Ui, skin: &Skin, server: &ServerConfig, live: Option<&ServerSnapshot>) -> El {
    let name = server.name.clone();
    let state = live.map(|s| &s.state);
    let marker_color = server.marker.color.map(|c| Color::srgb(c.hex())).unwrap_or(skin.text);

    let (dot_color, status_text, is_error) = match (state, live.and_then(|s| s.frame.as_deref())) {
        (Some(ServerState::Online), Some(frame)) => {
            let s = frame.now();
            let readings = format!(
                "CPU {} · Memory {} · {}",
                percent(s.cpu_usage),
                percent(memory_percent(s)),
                degrees(s.cpu_temp)
            );
            (skin.good, readings, false)
        }
        (Some(ServerState::Connecting), _) => (skin.warn, "Connecting…".to_owned(), false),
        (Some(ServerState::Installing), _) => (skin.warn, "Installing spo2…".to_owned(), false),
        (Some(ServerState::Offline { reason }), _) => (skin.bad, reason.clone(), true),
        (Some(ServerState::AuthStopped { reason }), _) => (skin.bad, format!("{reason} (paused)"), true),
        (Some(ServerState::Untrusted { .. }), _) => (skin.warn, "First contact: verify host key fingerprint".to_owned(), false),
        (Some(ServerState::HostKeyChanged { reason }), _) => (skin.bad, reason.clone(), true),
        (Some(ServerState::MissingSpo2 { os, arch }), _) => {
            (skin.warn, format!("spo2 is not installed on this server ({os} {arch})"), false)
        }
        (Some(ServerState::VersionMismatch { reason, .. }), _) => (skin.bad, reason.clone(), true),
        _ => (skin.dim, "Not connected".to_owned(), false),
    };

    let chip_fill = if skin.framed() { Color::WHITE } else { skin.track };
    let marker_chip = row()
        .key("marker-chip")
        .center_y()
        .gap(5.0)
        .px(7.0)
        .h(22.0)
        .radius(skin.corner().min(6.0))
        .fill(chip_fill)
        .border(if skin.classic_look() { 1.0 } else { 0.0 }, Color::BLACK)
        .child(icons::symbol(server.marker.icon.symbol(), 12.0, marker_color))
        .child(text(server.marker.label.clone()).key("label").font(skin.strong()).color(marker_color));

    let test_label = match state {
        Some(ServerState::AuthStopped { .. } | ServerState::Offline { .. } | ServerState::HostKeyChanged { .. }) => {
            "Reconnect"
        }
        _ => "Test",
    };
    let name_for_test = name.clone();
    let name_for_remove = name.clone();
    let actions = row()
        .key("actions")
        .center_y()
        .gap(6.0)
        .child(button(skin, "test", test_label, move |ui: &mut Ui, _: &mut Tx| {
            ui.test_server(&name_for_test);
        }))
        .child(button(skin, "remove", "Remove", move |ui: &mut Ui, _: &mut Tx| {
            ui.remove_server(&name_for_remove);
        }));

    let top = row()
        .key("top")
        .w_full()
        .center_y()
        .gap(10.0)
        .child(marker_chip)
        .child(
            col()
                .key("info")
                .grow(1.0)
                .flex_basis(0.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(name.clone()).key("target").truncate().font(skin.strong()).color(skin.text))
                .child(
                    row()
                        .key("status-row")
                        .center_y()
                        .gap(6.0)
                        .child(mark(Mark::Dot, dot_color))
                        .child(
                            text(status_text)
                                .key("status")
                                .grow(1.0)
                                .flex_basis(0.0)
                                .min_w(0.0)
                                .wrap()
                                .font(skin.small())
                                .color(if is_error { skin.bad } else { skin.dim }),
                        ),
                ),
        )
        .child(actions);

    let mut rows = vec![top];

    if let Some(ServerState::Untrusted { fingerprint, .. }) = state {
        let trust_name = name.clone();
        rows.push(
            col()
                .key("trust-prompt")
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(skin.corner().min(8.0))
                .fill(skin.track)
                .child(note(skin, "trust-about", "First contact. Verify this fingerprint before trusting the server:"))
                .child(text(fingerprint.clone()).key("fingerprint").w_full().wrap().font(skin.small().mono()).color(skin.text))
                .child(row().key("trust-actions").gap(8.0).child(main_button(
                    skin,
                    "trust-button",
                    "Trust",
                    move |ui: &mut Ui, _: &mut Tx| ui.trust_server(&trust_name),
                ))),
        );
    }

    let install_offer = match state {
        Some(ServerState::MissingSpo2 { os, arch }) => Some((os.as_str(), arch.as_str(), "Install spo2")),
        Some(ServerState::VersionMismatch { os, arch, update_remote: true, .. }) => {
            Some((os.as_str(), arch.as_str(), "Update spo2"))
        }
        _ => None,
    };
    if let Some((os, arch, verb)) = install_offer {
        let is_linux = os.eq_ignore_ascii_case("linux");
        let hist_on = ui.linux_history_opt.get(&name).copied().unwrap_or(false);
        let hist_name = name.clone();
        let install_name = name.clone();
        let mut box_rows = vec![note(
            skin,
            "install-about",
            format!("Copy spo2 to {name} ({os} {arch}) over SSH and place it in ~/.local/bin/spo2. Nothing is installed until you confirm."),
        )];
        if is_linux {
            box_rows.push(
                row()
                    .key("linux-history-row")
                    .center_y()
                    .gap(8.0)
                    .child(toggle(
                        skin,
                        "linux-history",
                        "Record 24h history as a user service",
                        hist_on,
                        move |ui: &mut Ui, _: &mut Tx| {
                            let entry = ui.linux_history_opt.entry(hist_name.clone()).or_insert(false);
                            *entry = !*entry;
                        },
                    ))
                    .child(note(skin, "linux-history-label", "Also turn on 24h history recording (systemd user service)")),
            );
        }
        box_rows.push(row().key("install-actions").gap(8.0).child(main_button(
            skin,
            "install-button",
            verb,
            move |ui: &mut Ui, _: &mut Tx| ui.install_server(&install_name),
        )));
        rows.push(
            col()
                .key("install-prompt")
                .w_full()
                .padding(10.0)
                .gap(6.0)
                .radius(skin.corner().min(8.0))
                .fill(skin.track)
                .children(box_rows),
        );
    }

    if let Some(step) = live.and_then(|s| s.power_step.as_ref()) {
        rows.push(
            col()
                .key("power-step")
                .w_full()
                .padding(10.0)
                .gap(4.0)
                .radius(skin.corner().min(8.0))
                .fill(skin.track)
                .child(note(skin, "power-about", format!("Optional one-time sudo step on {name} for processor power readings:")))
                .child(text(step.clone()).key("power-cmd").w_full().wrap().font(skin.small().mono()).color(skin.text)),
        );
    }

    if let Some(msg) = live.and_then(|s| s.note.as_ref()) {
        rows.push(note(skin, "server-note", msg.clone()));
    }

    rows.push(marker_editor(ui, skin, server));

    let hide = server.hide_when_offline;
    let hide_name = name.clone();
    rows.push(
        row()
            .key("hide-offline-row")
            .w_full()
            .center_y()
            .gap(12.0)
            .child(
                text("Hide quiet menu bar items when offline")
                    .key("name")
                    .grow(1.0)
                    .font(skin.body())
                    .color(skin.text),
            )
            .child(toggle(
                skin,
                "hide-when-offline",
                "Hide quiet menu bar items when offline",
                hide,
                move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(s) = c.server_mut(&hide_name) {
                            s.hide_when_offline = !hide;
                        }
                    });
                },
            )),
    );

    section(skin, format!("server-{name}"), "", String::new(), rows)
}

fn marker_editor(ui: &Ui, skin: &Skin, server: &ServerConfig) -> El {
    let name = server.name.clone();
    let fallback_edit = TextEdit::new(&server.marker.label);
    let edit_ref = ui.label_edits.get(&name).unwrap_or(&fallback_edit);

    let edit_name = name.clone();
    let submit_name = name.clone();
    let save_name = name.clone();
    let label_field = text_input(edit_ref, skin.body())
        .key("marker-label")
        .label(format!("Marker label for {name}"))
        .single_line()
        .color(skin.text)
        .placeholder("Label", skin.dim)
        .on_edit_opt(move |ui: &mut Ui| ui.label_edits.get_mut(&edit_name))
        .on_submit(move |ui: &mut Ui, _: &mut Tx| ui.commit_marker_label(&submit_name));
    let label_row = row()
        .key("label-row")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(text("Marker").key("title").w(58.0).font(skin.body()).color(skin.dim))
        .child(input_box(skin, "label-box", label_field).w(140.0))
        .child(button(skin, "save-label", "Save", move |ui: &mut Ui, _: &mut Tx| {
            ui.commit_marker_label(&save_name);
        }));

    let mut icon_row = row()
        .key("icons")
        .role("radiogroup")
        .label(format!("Marker icon for {name}"))
        .center_y()
        .flex_wrap()
        .gap(4.0);
    for icon in MarkerIcon::ALL {
        let on = server.marker.icon == icon;
        let icon_name = name.clone();
        icon_row = icon_row.child(
            row()
                .key(icon.name())
                .role("radio")
                .label(icon.name())
                .checked(on)
                .focusable(true)
                .size(26.0, 24.0)
                .center()
                .radius(skin.corner().min(6.0))
                .fill(if on { skin.accent.alpha(0.2) } else { skin.track })
                .border(if on { 1.5 } else { 0.5 }, if on { skin.accent } else { skin.hairline })
                .on_press(move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(s) = c.server_mut(&icon_name) {
                            s.marker.icon = icon;
                        }
                    });
                })
                .child(icons::symbol(icon.symbol(), 12.0, if on { skin.accent } else { skin.text })),
        );
    }

    let none_on = server.marker.color.is_none();
    let none_name = name.clone();
    let mut color_row = row()
        .key("colors")
        .role("radiogroup")
        .label(format!("Marker color for {name}"))
        .center_y()
        .flex_wrap()
        .gap(6.0)
        .child(
            row()
                .key("None")
                .role("radio")
                .label("No color")
                .checked(none_on)
                .focusable(true)
                .h(20.0)
                .px(7.0)
                .center()
                .radius(10.0)
                .fill(skin.track)
                .border(if none_on { 1.5 } else { 0.5 }, if none_on { skin.accent } else { skin.hairline })
                .on_press(move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(s) = c.server_mut(&none_name) {
                            s.marker.color = None;
                        }
                    });
                })
                .child(text("None").key("words").font(skin.small()).color(skin.text).a11y_hidden()),
        );
    for color in MarkerColor::ALL {
        let on = server.marker.color == Some(color);
        let color_name = name.clone();
        color_row = color_row.child(
            el().key(color.name())
                .role("radio")
                .label(color.name())
                .checked(on)
                .focusable(true)
                .size(18.0, 18.0)
                .radius(9.0)
                .fill(Color::srgb(color.hex()))
                .border(1.0, Color::WHITE.alpha(0.45))
                .outline(if on { 2.0 } else { 0.0 }, 2.0, skin.accent)
                .on_press(move |ui: &mut Ui, _: &mut Tx| {
                    ui.edit(|c| {
                        if let Some(s) = c.server_mut(&color_name) {
                            s.marker.color = Some(color);
                        }
                    });
                }),
        );
    }

    col()
        .key("marker-editor")
        .w_full()
        .gap(6.0)
        .child(label_row)
        .child(
            row()
                .key("icon-row")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text("Icon").key("title").w(58.0).font(skin.body()).color(skin.dim))
                .child(icon_row),
        )
        .child(
            row()
                .key("color-row")
                .w_full()
                .center_y()
                .gap(8.0)
                .child(text("Color").key("title").w(58.0).font(skin.body()).color(skin.dim))
                .child(color_row),
        )
}
