//! What a new user sees first: three choices, all of which General can change later.

use rune::{Color, El, Tx, col, row, text};

use super::parts::{main_button, note, section};
use super::skin::Skin;
use super::{Page, Ui, general};

pub fn page(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    let on = ui.save_choice;
    let mut choices = general::saving(ui, skin, on, move |ui: &mut Ui, _: &mut Tx| ui.save_choice = !on);
    choices.extend(general::login(ui, skin));
    let done = main_button(skin, "start", "Get started", |ui: &mut Ui, _: &mut Tx| {
        let save = ui.save_choice;
        ui.edit(|c| c.save_history = Some(save));
        ui.go(Page::Overview);
    });
    let hello = "SpO2 is already running in your menu bar. Click it there for a quick look, or open this window for everything.";
    col()
        .key("welcome")
        .w_full()
        .gap(skin.gap())
        .child(text(skin.say("Welcome to SpO2")).key("title").font(skin.figure()).color(skin.text))
        .child(text(skin.say(hello)).key("hello").w_full().wrap().font(skin.body()).color(skin.dim))
        .child(general::themes(ui, skin, dark, accent))
        .child(section(skin, "choices", "Set up", String::new(), choices))
        .child(
            row()
                .key("end")
                .w_full()
                .center_y()
                .gap(12.0)
                .child(row().key("later").grow(1.0).flex_basis(0.0).min_w(0.0).child(note(skin, "words", skin.say("You can change all of this in General."))))
                .child(done),
        )
}
