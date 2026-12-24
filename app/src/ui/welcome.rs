//! What a new user sees first: three choices, all of which General can change later.

use rune::{Color, El, Tx, col, row, text};

use super::parts::{main_button, note, section};
use super::skin::Skin;
use super::{Page, Ui, aqua_pages, general};

pub fn page(ui: &Ui, skin: &Skin, dark: bool, accent: Color) -> El {
    let on = ui.save_choice;
    let mut choices = general::saving(ui, skin, on, move |ui: &mut Ui, _: &mut Tx| ui.save_choice = !on);
    choices.extend(general::login(ui, skin));
    if skin.aqua_look() {
        choices = aqua_pages::set_up(ui, skin);
    }
    let done = main_button(skin, "start", "Get started", |ui: &mut Ui, _: &mut Tx| {
        let save = ui.save_choice;
        ui.edit(|c| c.save_history = Some(save));
        ui.go(Page::Overview);
    });
    let hello = "SpO2 is already running in your menu bar. Click it there for a quick look, or open this window for everything.";
    col()
        .key("welcome")
        // A column no wider than is easy to read, in the middle of the window.
        .w(668.0)
        .self_center()
        .gap(skin.gap())
        .child(text("Welcome to SpO2").key("title").font(skin.display(26.0, 700.0)).color(skin.text))
        .child(text(hello).key("hello").w_full().wrap().font(skin.body()).color(skin.dim))
        .child(general::themes(ui, skin, dark, accent))
        .child(section(skin, "choices", "Set up", String::new(), choices))
        .child(
            row()
                .key("end")
                .w_full()
                .center_y()
                .gap(12.0)
                .child(row().key("later").grow(1.0).flex_basis(0.0).min_w(0.0).child(note(skin, "words", "You can change all of this in General.")))
                .child(done),
        )
}
