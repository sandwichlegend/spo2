//! The Servers page: adding, testing and removing servers, trusting their keys, installing `spo2`
//! there, and what marks each in the menu bar.

use std::time::Duration;

use rune::{Color, El, LiveRegion, Shape, TextEdit, Tx, col, el, row, text, text_input};

use super::parts::{Mark, button, main_button, mark, note, section, toggle};
use super::skin::Skin;
use super::{Ui, icons};
use crate::access::Code;
use crate::fleet::ServerState;
use crate::frame::{degrees, memory_percent, percent};
use crate::monitor::Command;
use crate::pair_qr::{MARGIN, qr};
use crate::server_list::{MarkerColor, MarkerIcon, ServerEntry};
use crate::ssh::Trouble;

pub fn page(ui: &Ui, skin: &Skin) -> El {
    let page = col().key("servers").w_full().gap(skin.gap()).child(adding(ui, skin)).child(watchers(ui, skin));
    if ui.config.servers.is_empty() {
        let words = "No servers added yet. Add an SSH alias, user@address or pairing code above. To get a code, open Servers in SpO2 on the other Mac, or run spo2 pair on Linux.";
        return page.child(section(skin, "servers-empty", "Servers", "", vec![note(skin, "empty", words)]));
    }
    page.children(ui.config.servers.iter().map(|server| card(ui, skin, server)))
}

/// A press that sends a command about the server.
fn send(server: &ServerEntry, command: fn(String) -> Command) -> impl Fn(&mut Ui, &mut Tx) + use<> {
    let name = server.name.clone();
    move |ui, _| _ = ui.commands.send(command(name.clone()))
}

/// A press that changes the server's settings.
fn change<F: Fn(&mut ServerEntry)>(server: &ServerEntry, change: F) -> impl Fn(&mut Ui, &mut Tx) + use<F> {
    let name = server.name.clone();
    move |ui, _| ui.edit_server(&name, &change)
}

fn boxed(skin: &Skin, field: El) -> El {
    let face = if skin.dark && !skin.framed() { Color::WHITE.alpha(0.08) } else { Color::WHITE };
    let edge = if skin.classic_look() { Color::BLACK } else { skin.hairline };
    row().key("box").h(26.0).px(8.0).center_y().radius(skin.corner().min(6.0)).fill(face).border(1.0, edge).child(field.w_full())
}

fn adding(ui: &Ui, skin: &Skin) -> El {
    let field = text_input(&ui.server_draft, skin.body())
        .key("server-input")
        .label("SSH alias, user@address or pairing code")
        .single_line()
        .color(skin.text)
        .placeholder("SSH alias, user@address or pairing code", skin.dim)
        .on_edit(|ui: &mut Ui| &mut ui.server_draft)
        .on_submit(|ui: &mut Ui, _: &mut Tx| ui.add_drafted_server());
    let entry = row()
        .key("entry")
        .w_full()
        .center_y()
        .gap(8.0)
        .child(boxed(skin, field).grow(1.0).flex_basis(0.0).min_w(0.0))
        .child(main_button(skin, "add-server", "Add", |ui: &mut Ui, _: &mut Tx| ui.add_drafted_server()));
    let mut rows = vec![entry];
    rows.extend(ui.server_error.as_ref().map(|error| note(skin, "add-error", error).color(skin.bad)));
    rows.extend(ui.fleet.pairing.as_ref().map(|news| note(skin, "pairing", news)));
    if !ui.fleet.suggestions.is_empty() {
        let pills = ui.fleet.suggestions.iter().take(12).cloned().map(|name| {
            button(skin, format!("suggest-{name}"), &name.clone(), move |ui: &mut Ui, _: &mut Tx| ui.add_server(&name))
        });
        rows.push(note(skin, "suggestions-note", "From your SSH config (none are added automatically):"));
        rows.push(row().key("suggestions-list").w_full().flex_wrap().gap(6.0).children(pills));
    }
    section(skin, "add-server-section", "Watch another computer", "", rows)
}

/// Lets another computer watch this Mac, and lists those that may.
fn watchers(ui: &Ui, skin: &Skin) -> El {
    let access = &ui.fleet.access;
    let status = |words: &str| note(skin, "code-status", words).live_region(LiveRegion::Polite);
    let make = |words| row().key("code-actions").child(button(skin, "make-code", words, |ui: &mut Ui, _: &mut Tx| _ = ui.commands.send(Command::MakeCode)));
    let mut rows = match &access.code {
        _ if ui.config.save_history != Some(true) => {
            let on = button(skin, "history-on", "Turn on history", |ui: &mut Ui, _: &mut Tx| ui.edit(|c| c.save_history = Some(true)));
            let words = "Pairing needs history on, which keeps SpO2 running after you quit the app. History is saved on this Mac, and nothing leaves it unless you let another computer read it.";
            vec![note(skin, "needs-history", words), row().key("history-actions").child(on)]
        }
        Code::None => vec![status("Make a code here, then paste it into Servers in SpO2 on the other computer. That computer can then see this Mac's readings and history, and nothing else."), make("Make a code")],
        Code::Making => vec![status("Making a code…")],
        Code::Ready { code, expires } => {
            let (copied, expires) = (ui.copied == Some(*expires), *expires);
            let secret = code.clone();
            let copy = main_button(skin, "copy-code", if copied { "Copied" } else { "Copy" }, move |ui: &mut Ui, tx: &mut Tx| {
                // Off the clipboard again once it no longer works.
                tx.copy_secret(secret.clone(), Duration::from_secs(10 * 60));
                tx.announce("Copied", LiveRegion::Polite);
                ui.copied = Some(expires);
            });
            let words = "Point an iPhone's camera at this, or paste the code into Servers in SpO2 on the other computer. It works once, within ten minutes. Whoever uses it can only watch.";
            // A word joiner after each hyphen, or the first line would end at "spo2-".
            let shown = monospace(skin, "words", &code.replace('-', "-\u{2060}")).wrap_anywhere();
            vec![prompt(skin, "code", 8.0).child(status(words)).children(picture(code)).child(shown.label("Pairing code")).child(row().key("code-actions").child(copy))]
        }
        Code::Used(name) => vec![status(&format!("{name} used the code and can now watch this Mac.")), make("Make another code")],
        Code::Expired => vec![status("The code expired before anyone used it."), make("Make a new code")],
        Code::Failed(why) => vec![status(why).color(skin.bad), make("Make a code")],
    };
    if !access.clients.is_empty() {
        rows.push(note(skin, "clients-about", "These computers can watch this Mac:"));
    }
    rows.extend(access.clients.iter().map(|name| {
        let gone = name.clone();
        let remove = button(skin, "remove", "Remove", move |ui: &mut Ui, _: &mut Tx| _ = ui.commands.send(Command::RemoveClient(gone.clone())));
        row()
            .key(format!("client-{name}"))
            .w_full()
            .center_y()
            .gap(12.0)
            .child(text(name.clone()).key("name").grow(1.0).flex_basis(0.0).min_w(0.0).truncate().font(skin.body()).color(skin.text))
            .child(remove.label(format!("Remove {name}")))
    }));
    section(skin, "watchers", "Let another computer watch this Mac", "", rows)
}

/// The code for an iPhone's camera, in whole points so that its squares stay sharp.
fn picture(code: &str) -> Option<El> {
    const SQUARE: f32 = 3.0;
    let qr = qr(code)?;
    let side = (qr.size() + 2 * MARGIN) as f32 * SQUARE;
    let squares = move |_: [f32; 2], _: f32| {
        let dark = (0..qr.size()).flat_map(|y| (0..qr.size()).map(move |x| (x, y))).filter(|&(x, y)| qr.get_module(x, y));
        dark.fold(Shape::new(), |shape, (x, y)| {
            let [left, top] = [x, y].map(|at| (at + MARGIN) as f32 * SQUARE);
            shape.rect([left, top, SQUARE, SQUARE], Color::BLACK)
        })
    };
    Some(el().key("qr").role("img").label("QR code for pairing an iPhone").size(side, side).fill(Color::WHITE).shape_with(squares))
}

/// A box for something that asks the user to act.
fn prompt(skin: &Skin, key: &'static str, gap: f32) -> El {
    col().key(key).w_full().padding(10.0).gap(gap).radius(skin.corner().min(8.0)).fill(skin.track)
}

fn monospace(skin: &Skin, key: &'static str, words: &str) -> El {
    text(words.to_owned()).key(key).w_full().wrap().font(skin.small().mono()).color(skin.text)
}

/// Human-readable reason for a server's trouble, shared with the Instrument offline screen.
pub fn trouble_reason(trouble: &Trouble) -> String {
    match trouble {
        Trouble::Untrusted(_) => "First contact: verify host key fingerprint".to_owned(),
        Trouble::MissingSpo2(system) => format!("spo2 is not installed on this server ({system})"),
        Trouble::AuthFailed(reason) => format!("{reason} (paused)"),
        Trouble::HostKeyChanged(reason) | Trouble::Unreachable(reason) | Trouble::VersionMismatch { reason, .. } => {
            reason.clone()
        }
    }
}

fn card(ui: &Ui, skin: &Skin, server: &ServerEntry) -> El {
    let name = &server.name;
    let live = ui.fleet.servers.get(name).cloned().unwrap_or_default();
    let (dot, status) = match &live.state {
        ServerState::Idle => (skin.dim, "Not connected".to_owned()),
        ServerState::Connecting => (skin.warn, "Connecting…".to_owned()),
        ServerState::Installing => (skin.warn, "Installing spo2…".to_owned()),
        ServerState::Online => {
            let readings = live.frame.as_ref().map(|frame| {
                let s = frame.now();
                format!("CPU {} · Memory {} · {}", percent(s.cpu_usage), percent(memory_percent(s)), degrees(s.cpu_temp))
            });
            (skin.good, readings.unwrap_or_default())
        }
        ServerState::Down(trouble) => {
            let dot = match trouble {
                Trouble::Untrusted(_) | Trouble::MissingSpo2(_) => skin.warn,
                _ => skin.bad,
            };
            (dot, trouble_reason(trouble))
        }
    };
    let ink = server.marker.color.map_or(skin.text, |color| Color::srgb(color.hex()));
    let marker = row()
        .key("marker-chip")
        .center_y()
        .gap(5.0)
        .px(7.0)
        .h(22.0)
        .radius(skin.corner().min(6.0))
        .fill(if skin.framed() { Color::WHITE } else { skin.track })
        .border(if skin.classic_look() { 1.0 } else { 0.0 }, Color::BLACK)
        .child(icons::glyph(server.marker.icon.glyph(), 14.0, ink))
        .child(text(server.marker.label.clone()).key("label").font(skin.strong()).color(ink));
    let status = note(skin, "status", status).grow(1.0).flex_basis(0.0).min_w(0.0).color(if dot == skin.bad { dot } else { skin.dim });
    let info = col()
        .key("info")
        .grow(1.0)
        .flex_basis(0.0)
        .min_w(0.0)
        .gap(2.0)
        .child(text(name.clone()).key("target").truncate().font(skin.strong()).color(skin.text))
        .child(row().key("status-row").center_y().gap(6.0).child(mark(Mark::Dot, dot)).child(status));
    let again = matches!(
        live.state,
        ServerState::Down(Trouble::AuthFailed(_) | Trouble::Unreachable(_) | Trouble::HostKeyChanged(_))
    );
    let gone = name.clone();
    let actions = row()
        .key("actions")
        .center_y()
        .gap(6.0)
        .child(button(skin, "test", if again { "Reconnect" } else { "Test" }, send(server, Command::TestServer)))
        .child(button(skin, "remove", "Remove", move |ui: &mut Ui, _: &mut Tx| ui.remove_server(&gone)));
    let mut rows = vec![row().key("top").w_full().center_y().gap(10.0).child(marker).child(info).child(actions)];

    if let ServerState::Down(Trouble::Untrusted(key)) = &live.state {
        rows.push(
            prompt(skin, "trust-prompt", 6.0)
                .child(note(skin, "trust-about", "First contact. Verify this fingerprint before trusting the server:"))
                .child(monospace(skin, "fingerprint", &key.fingerprint))
                .child(row().key("trust-actions").gap(8.0).child(
                    main_button(skin, "trust-button", "Trust", send(server, Command::TrustServer)),
                )),
        );
    }
    if let Some(system) = live.state.install_target(live.update.as_ref()) {
        let about = format!("Copy spo2 to {name} ({system}) over SSH and place it in ~/.local/bin/spo2. Nothing is installed until you confirm.");
        let verb = if matches!(live.state, ServerState::Down(Trouble::MissingSpo2(_))) { "Install spo2" } else { "Update spo2" };
        let (with_history, target, to_switch) = (ui.with_history.contains(name), name.clone(), name.clone());
        let history = system.is_linux().then(|| {
            let switch = toggle(skin, "linux-history", "Record 24h history as a user service", with_history, move |ui: &mut Ui, _: &mut Tx| {
                if !ui.with_history.remove(&to_switch) {
                    ui.with_history.insert(to_switch.clone());
                }
            });
            let words = "Also turn on 24h history recording (systemd user service)";
            row().key("linux-history-row").center_y().gap(8.0).child(switch).child(note(skin, "linux-history-label", words))
        });
        let install = main_button(skin, "install-button", verb, move |ui: &mut Ui, _: &mut Tx| {
            let command = Command::InstallServer { name: target.clone(), enable_history: ui.with_history.contains(&target) };
            ui.commands.send(command).ok();
        });
        rows.push(
            prompt(skin, "install-prompt", 6.0)
                .child(note(skin, "install-about", about))
                .children(history)
                .child(row().key("install-actions").gap(8.0).child(install)),
        );
    }
    if let Some(step) = &live.power_step {
        let about = format!("Optional one-time sudo step on {name} for processor power readings:");
        rows.push(prompt(skin, "power-step", 4.0).child(note(skin, "power-about", about)).child(monospace(skin, "power-cmd", step)));
    }
    rows.extend(live.note.map(|words| note(skin, "server-note", words)));
    rows.push(marker_editor(ui, skin, server));

    let (hide, about) = (server.hide_when_offline, "Hide quiet menu bar items when offline");
    rows.push(
        row()
            .key("hide-offline-row")
            .w_full()
            .center_y()
            .gap(12.0)
            .child(text(about).key("name").grow(1.0).font(skin.body()).color(skin.text))
            .child(toggle(skin, "hide-when-offline", about, hide, change(server, move |s| s.hide_when_offline = !hide))),
    );
    section(skin, format!("server-{name}"), "", "", rows)
}

fn marker_editor(ui: &Ui, skin: &Skin, server: &ServerEntry) -> El {
    let (name, marker) = (&server.name, &server.marker);
    let line = |key: &'static str, title: &'static str, inside: El| {
        let title = text(title).key("title").w(58.0).font(skin.body()).color(skin.dim);
        row().key(key).w_full().center_y().gap(8.0).child(title).child(inside)
    };
    let radio = |made: El, key: &'static str, label: &str, on: bool| {
        made.key(key).role("radio").label(label).checked(on).focusable(true)
    };
    let edge = |on: bool| if on { (1.5, skin.accent) } else { (0.5, skin.hairline) };

    let (saved, submitted, typed, label) = (name.clone(), name.clone(), name.clone(), marker.label.clone());
    let field = text_input(ui.label_edits.get(name).unwrap_or(&TextEdit::new(&label)), skin.body())
        .key("marker-label")
        .label(format!("Marker label for {name}"))
        .single_line()
        .color(skin.text)
        .placeholder("Label", skin.dim)
        .on_edit(move |ui: &mut Ui| ui.label_edits.entry(typed.clone()).or_insert_with(|| TextEdit::new(&label)))
        .on_submit(move |ui: &mut Ui, _: &mut Tx| ui.save_label(&submitted));
    let save = button(skin, "save-label", "Save", move |ui: &mut Ui, _: &mut Tx| ui.save_label(&saved));

    let icons = MarkerIcon::ALL.map(|icon| {
        let on = marker.icon == icon;
        let (width, color) = edge(on);
        radio(row(), icon.name(), icon.name(), on)
            .size(26.0, 24.0)
            .center()
            .radius(skin.corner().min(6.0))
            .fill(if on { skin.accent.alpha(0.2) } else { skin.track })
            .border(width, color)
            .on_press(change(server, move |s| s.marker.icon = icon))
            .child(icons::glyph(icon.glyph(), 14.0, if on { skin.accent } else { skin.text }))
    });
    let (width, color) = edge(marker.color.is_none());
    let none = radio(row(), "None", "No color", marker.color.is_none())
        .h(20.0)
        .px(7.0)
        .center()
        .radius(10.0)
        .fill(skin.track)
        .border(width, color)
        .on_press(change(server, |s| s.marker.color = None))
        .child(text("None").key("words").font(skin.small()).color(skin.text).a11y_hidden());
    let colors = MarkerColor::ALL.map(|color| {
        let on = marker.color == Some(color);
        radio(el(), color.name(), color.name(), on)
            .size(18.0, 18.0)
            .radius(9.0)
            .fill(Color::srgb(color.hex()))
            .border(1.0, Color::WHITE.alpha(0.45))
            .outline(if on { 2.0 } else { 0.0 }, 2.0, skin.accent)
            .on_press(change(server, move |s| s.marker.color = Some(color)))
    });
    let group = |key: &'static str, what: &str, gap: f32| {
        row().key(key).role("radiogroup").label(format!("Marker {what} for {name}")).center_y().flex_wrap().gap(gap)
    };
    col()
        .key("marker-editor")
        .w_full()
        .gap(6.0)
        .child(line("label-row", "Marker", boxed(skin, field).w(140.0)).child(save))
        .child(line("icon-row", "Icon", group("icons", "icon", 4.0).children(icons)))
        .child(line("color-row", "Color", group("colors", "color", 6.0).child(none).children(colors)))
}
