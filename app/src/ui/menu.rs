//! What a control lets down: macOS's own menu in the Instrument theme, and one drawn as its day drew
//! it in the old ones.

use std::rc::Rc;

use rune::{Align, Color, El, Key, KeyEvent, PopupItem, PopupMenu, Shape, Side, Tx, col, el, row, text};

use super::skin::{Skin, hex};
use super::{Ui, aqua, platinum};
use crate::config::Theme;

type Pick = Rc<dyn Fn(&mut Ui, usize, &mut Tx)>;

/// A drawn menu that is open.
pub struct Menu {
    /// The key of what let it down.
    anchor: &'static str,
    items: Vec<String>,
    /// The one a pop-up button shows, which opens over the button.
    chosen: Option<usize>,
    lit: Option<usize>,
    pick: Pick,
}

impl Menu {
    /// The item an arrow key goes to, round the ends.
    fn step(&self, down: bool) -> usize {
        let last = self.items.len().saturating_sub(1);
        match (self.lit, down) {
            (None, true) => 0,
            (Some(at), true) => if at == last { 0 } else { at + 1 },
            (None | Some(0), false) => last,
            (Some(at), false) => at - 1,
        }
    }
}

/// The height of an item, and of the air over the first one.
const ITEM: f32 = 18.0;
const AIR: f32 = 4.0;

/// Opens a menu of `items` at the control keyed `anchor`. `pick` gets the place of the one picked.
pub fn open(ui: &mut Ui, tx: &mut Tx, anchor: &'static str, items: Vec<String>, chosen: Option<usize>, pick: impl Fn(&mut Ui, usize, &mut Tx) + 'static) {
    if ui.config.theme != Theme::Instrument {
        ui.menu = Some(Menu { anchor, items, chosen, lit: chosen, pick: Rc::new(pick) });
        return;
    }
    let mut menu = PopupMenu::new().items(items.into_iter().enumerate().map(|(at, name)| PopupItem::new(at.to_string(), name).checked(chosen == Some(at))));
    if let Some(at) = chosen {
        menu = menu.selected(at.to_string());
    }
    tx.popup_menu(menu, anchor, move |ui: &mut Ui, picked, tx| {
        if let Some(at) = picked.and_then(|id| id.parse().ok()) {
            pick(ui, at, tx);
        }
    });
}

fn choose(ui: &mut Ui, at: usize, tx: &mut Tx) {
    if let Some(menu) = ui.menu.take() {
        (menu.pick)(ui, at, tx);
    }
}

fn key(ui: &mut Ui, event: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(menu) = &mut ui.menu else { return false };
    match &event.key {
        Key::Down => menu.lit = Some(menu.step(true)),
        Key::Up => menu.lit = Some(menu.step(false)),
        Key::Enter => match menu.lit {
            Some(at) => choose(ui, at, tx),
            None => ui.menu = None,
        },
        Key::Text(typed) if typed == " " => match menu.lit {
            Some(at) => choose(ui, at, tx),
            None => ui.menu = None,
        },
        Key::Escape => ui.menu = None,
        _ => return false,
    }
    true
}

/// A window's `root` with the open menu over it. The menu goes when the window loses focus, which only a root hears of.
pub fn over(ui: &Ui, skin: &Skin, root: El) -> El {
    root.children(view(ui, skin)).on_window_focus(|ui: &mut Ui, focused, _: &mut Tx| {
        if !focused {
            ui.menu = None;
        }
    })
}

fn view(ui: &Ui, skin: &Skin) -> Option<El> {
    let menu = ui.menu.as_ref()?;
    let classic = skin.classic_look();
    let items = menu.items.iter().enumerate().map(|(at, name)| {
        let lit = menu.lit == Some(at);
        let ink = if lit { Color::WHITE } else { Color::BLACK };
        let check = (menu.chosen == Some(at)).then(|| el().key("check").absolute(7.0, 4.0).size(9.0, 10.0).a11y_hidden().shape(Shape::new().stroke(vec![[1.0, 5.5], [3.5, 9.0], [8.0, 0.5]], 1.75, ink)));
        row()
            .key(format!("item{at}"))
            .role(if menu.chosen.is_some() { "menuitemradio" } else { "menuitem" })
            .label(name.clone())
            .checked(menu.chosen == Some(at))
            .w_full()
            .h(ITEM)
            .pl(if classic { 14.0 } else { aqua::POPUP_WORDS + aqua::POPUP_REACH })
            .pr(20.0)
            .center_y()
            .fill(if lit { hex(if classic { 0x333399 } else { aqua::CHOSEN }) } else { Color::TRANSPARENT })
            .on_hover_change(move |ui: &mut Ui, inside, _: &mut Tx| {
                if let Some(menu) = &mut ui.menu {
                    if inside {
                        menu.lit = Some(at);
                    } else if menu.lit == Some(at) {
                        menu.lit = None;
                    }
                }
            })
            .on_press(move |ui: &mut Ui, tx: &mut Tx| choose(ui, at, tx))
            .children(check)
            .child(text(name.clone()).key("words").font(if classic { skin.display(12.0, 400.0) } else { skin.font(13.0, 400.0) }).color(ink).a11y_hidden())
    });
    let list = col().key("menu").role("menu").children(items);
    let list = if classic { platinum::menu(list) } else { aqua::menu(list, true) };
    let list = match menu.chosen {
        // Its words lie on the button's own.
        Some(at) => list
            .min_w(aqua::POPUP[0] + aqua::POPUP_REACH)
            .anchored(format!("{}-reach", menu.anchor), Side::Bottom, Align::Start, -(aqua::POPUP[1] + ITEM) / 2.0 - AIR - ITEM * at as f32)
            .anchored_flip(false),
        None => list.anchored(menu.anchor, Side::Bottom, Align::Start, if classic { 0.0 } else { 1.0 }),
    };
    Some(
        list.modal(true, |ui: &mut Ui| ui.menu = None)
            .key_layer(key)
            .hit(),
    )
}
