// SPDX-License-Identifier: MIT
//! Using the engine from outside, with events only.
use knight_engine::accesskit::{self, ActionData, ActionRequest, NodeId, TreeId};
use knight_engine::*;
use std::path::Path;

fn ui() -> Ui {
    Ui::new(Fonts::in_folder(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../testing/fonts")), "Test")
}

fn click(ui: &mut Ui, x: f32, y: f32) {
    for pressed in [true, false] {
        ui.event(Event::Button { button: 1, pressed, x, y });
    }
}

fn middle(ui: &Ui, id: Id) -> (f32, f32) {
    let r = ui.rect(id);
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn press(ui: &mut Ui, key: Key, held: &str) -> bool {
    let modifiers = Modifiers { shift: held.contains('S'), ctrl: held.contains('C'), alt: held.contains('A') };
    ui.event(Event::Key { key, modifiers, repeat: false })
}

/// An entry with this text and the keyboard.
fn entry(text: &str) -> (Ui, Id) {
    let mut ui = ui();
    let e = ui.entry(text, "hint");
    ui.add(ui.root(), e);
    ui.layout(200.0, 100.0);
    ui.focus(Some(e));
    (ui, e)
}

fn selection(ui: &mut Ui) -> (usize, usize) {
    let s = ui.text_input().unwrap().selection;
    (s.start, s.end)
}

#[test]
fn looking_inside() {
    let mut ui = ui();
    let (row, a, b) = (ui.row(0.0), ui.text("a"), ui.text("b"));
    ui.add(ui.root(), row);
    ui.add(row, b);
    ui.add_at(row, a, 0);
    ui.move_to(a, 9);
    assert_eq!(ui.children(row), [b, a]);
    ui.move_to(a, 0);
    ui.set_visible(row, false);
    assert_eq!((ui.children(row), ui.children(a)), (vec![a, b], vec![]));
    assert_eq!((ui.is_visible(row), ui.is_visible(a)), (false, true));
}

#[test]
fn clicking() {
    let mut ui = ui();
    let row = ui.row(4.0);
    let (a, b) = (ui.button("A"), ui.button("B"));
    let s = ui.switch(false);
    for c in [a, b, s] {
        ui.add(row, c);
    }
    ui.add(ui.root(), row);
    ui.layout(400.0, 100.0);
    let (x, y) = middle(&ui, a);
    click(&mut ui, x, y);
    // Letting go elsewhere is not a click.
    ui.event(Event::Button { button: 1, pressed: true, x, y });
    let (x, y) = middle(&ui, b);
    ui.event(Event::Button { button: 1, pressed: false, x, y });
    let (x, y) = middle(&ui, s);
    click(&mut ui, x, y);
    assert_eq!(ui.take_actions(), [Action::Clicked(a), Action::Toggled(s, true)]);
    ui.set_enabled(row, false);
    click(&mut ui, x, y);
    assert_eq!((ui.take_actions(), ui.focused()), (vec![], None));
    // Removed while the button is down on it.
    ui.set_enabled(row, true);
    ui.event(Event::Button { button: 1, pressed: true, x, y });
    ui.remove(s);
    ui.event(Event::Button { button: 1, pressed: false, x, y });
    ui.layout(400.0, 100.0);
    assert!(!ui.exists(s) && ui.take_actions().is_empty());
}

#[test]
fn keyboard_only() {
    let mut ui = ui();
    let (a, hidden, off) = (ui.button("A"), ui.button("H"), ui.button("O"));
    let group = ui.row(0.0);
    let radios = [0; 3].map(|_| ui.empty_button(Press::Radio));
    radios.iter().for_each(|r| ui.add(group, *r));
    let slider = ui.slider(0.0, 10.0, 2.0, 4.0);
    for c in [a, hidden, off, group, slider] {
        ui.add(ui.root(), c);
    }
    ui.set_visible(hidden, false);
    ui.set_enabled(off, false);
    ui.set_on(radios[1], true);
    ui.layout(200.0, 300.0);
    let tab = |ui: &mut Ui, held| {
        press(ui, Key::Tab, held);
        ui.focused().unwrap()
    };
    assert_eq!([(); 4].map(|_| tab(&mut ui, "")), [a, radios[1], slider, a]);
    assert_eq!([(); 2].map(|_| tab(&mut ui, "S")), [slider, radios[1]]);
    press(&mut ui, Key::Right, "");
    press(&mut ui, Key::Right, "");
    assert_eq!(ui.focused(), Some(radios[0]));
    assert_eq!(radios.map(|r| ui.is_on(r)), [true, false, false]);
    tab(&mut ui, "");
    press(&mut ui, Key::Right, "");
    press(&mut ui, Key::End, "");
    press(&mut ui, Key::Right, "");
    tab(&mut ui, "");
    press(&mut ui, Key::Space, "");
    let expected = [
        Action::Toggled(radios[2], true),
        Action::Toggled(radios[0], true),
        Action::Changed(slider),
        Action::Changed(slider),
        Action::Clicked(a),
    ];
    assert_eq!((ui.take_actions(), ui.value(slider)), (expected.to_vec(), 10.0));
}

#[test]
fn editing() {
    let (mut ui, e) = entry("one two");
    press(&mut ui, Key::Backspace, "C");
    ui.event(Event::Text("a\nb\u{7}".into()));
    assert_eq!(ui.text_of(e), "one a b");
    press(&mut ui, Key::Home, "S");
    press(&mut ui, Key::Letter('x'), "C");
    assert_eq!(ui.text_of(e), "");
    // Family emoji and a letter with a separate accent are one step each.
    ui.event(Event::Text("👨‍👩‍👧e\u{301}x".into()));
    press(&mut ui, Key::Left, "");
    press(&mut ui, Key::Backspace, "");
    assert_eq!(ui.text_of(e), "👨‍👩‍👧x");
    press(&mut ui, Key::Backspace, "");
    assert_eq!(ui.text_of(e), "x");
    press(&mut ui, Key::Delete, "");
    press(&mut ui, Key::Delete, "");
    assert!(press(&mut ui, Key::Letter('v'), "C") && press(&mut ui, Key::Enter, ""));
    assert!(!press(&mut ui, Key::Letter('q'), "C"));
    let actions = ui.take_actions();
    assert!(actions.contains(&Action::Copy("one a b".into())));
    assert_eq!(actions[actions.len() - 2..], [Action::Paste, Action::Submitted(e)]);
}

#[test]
fn selecting() {
    let (mut ui, e) = entry("hello world");
    press(&mut ui, Key::Left, "CS");
    assert_eq!(selection(&mut ui), (6, 11));
    press(&mut ui, Key::Left, "");
    assert_eq!(selection(&mut ui), (6, 6));
    press(&mut ui, Key::Letter('a'), "C");
    press(&mut ui, Key::Right, "");
    assert_eq!(selection(&mut ui), (11, 11));
    // With the mouse, from the end to before the start.
    let r = ui.rect(e);
    ui.event(Event::Button { button: 1, pressed: true, x: r.x + r.w - 5.0, y: r.y + 10.0 });
    ui.event(Event::PointerMove { x: -50.0, y: 90.0 });
    assert_eq!(selection(&mut ui), (0, 11));
    ui.event(Event::Text("x".into()));
    assert_eq!(ui.text_of(e), "x");
}

#[test]
fn right_to_left() {
    let (mut ui, e) = entry("");
    let start = ui.text_input().unwrap().cursor.x;
    ui.event(Event::Text("שלום".into()));
    let area = ui.rect(e);
    let typed = ui.text_input().unwrap().cursor.x;
    // The text hangs on the right edge and grows to the left.
    assert!(start < area.x + 15.0 && typed > area.x + area.w / 2.0 && typed < area.x + area.w - 30.0);
    press(&mut ui, Key::Home, "");
    let home = ui.text_input().unwrap().cursor.x;
    assert!(home > typed + 20.0);
    // Arrows go where they point.
    press(&mut ui, Key::Left, "");
    assert_eq!(selection(&mut ui), (2, 2));
    press(&mut ui, Key::Backspace, "");
    assert_eq!(ui.text_of(e), "לום");
}

#[test]
fn input_method() {
    let (mut ui, e) = entry("ab");
    press(&mut ui, Key::Left, "");
    ui.event(Event::Preedit("かな".into(), 3));
    let during = ui.text_input().unwrap();
    assert_eq!((ui.text_of(e), during.selection), ("ab", 1..1));
    ui.event(Event::Preedit("かな".into(), 6));
    assert!(ui.text_input().unwrap().cursor.x > during.cursor.x);
    ui.event(Event::Text("仮名".into()));
    assert_eq!(selection(&mut ui), (7, 7));
    assert_eq!(ui.text_of(e), "a仮名b");
    // Unfinished text goes away with the focus, and bad positions are fixed.
    ui.event(Event::Preedit("か".into(), 1));
    ui.focus(None);
    assert_eq!(ui.take_actions(), [Action::Changed(e)]);
    assert_eq!(ui.text_of(e), "a仮名b");
    assert!(!ui.event(Event::Text("x".into())));
}

#[test]
fn scrolling() {
    let mut ui = ui();
    let (scroll, list) = (ui.scroll(), ui.column(0.0));
    ui.set_expand(scroll, false, true);
    ui.add(ui.root(), scroll);
    ui.add(scroll, list);
    let buttons: Vec<Id> = (0..20).map(|i| ui.button(&i.to_string())).collect();
    buttons.iter().for_each(|b| ui.add(list, *b));
    ui.layout(100.0, 100.0);
    assert!(ui.rect(buttons[19]).y > 400.0);
    ui.event(Event::PointerMove { x: 50.0, y: 50.0 });
    assert!(ui.event(Event::Scroll { y: 48.0 }));
    ui.layout(100.0, 100.0);
    assert!(ui.rect(buttons[0]).y < -40.0);
    // Going backwards from nothing reaches the last one, which scrolls there.
    press(&mut ui, Key::Tab, "S");
    ui.layout(100.0, 100.0);
    let r = ui.rect(buttons[19]);
    assert!(r.y > 0.0 && r.y + r.h <= 100.0, "{r:?}");
    assert!(!ui.event(Event::Scroll { y: 48.0 }));
}

#[test]
fn dragging_a_scroll_bar() {
    let mut ui = ui();
    let (scroll, list) = (ui.scroll(), ui.column(0.0));
    ui.set_expand(scroll, false, true);
    ui.add(ui.root(), scroll);
    ui.add(scroll, list);
    let buttons: Vec<Id> = (0..20).map(|i| ui.button(&i.to_string())).collect();
    buttons.iter().for_each(|b| ui.add(list, *b));
    ui.layout(100.0, 100.0);
    let top = |ui: &mut Ui| {
        ui.layout(100.0, 100.0);
        ui.rect(buttons[0]).y
    };
    let button = |pressed, y| Event::Button { button: 1, pressed, x: 96.0, y };
    let first = top(&mut ui);
    // Taking it doesn't move it.
    ui.event(button(true, 5.0));
    assert!((top(&mut ui) - first).abs() < 1.0);
    ui.event(Event::PointerMove { x: 300.0, y: 25.0 });
    let moved = top(&mut ui);
    assert!(moved < first - 80.0, "{moved}");
    ui.event(Event::PointerMove { x: 96.0, y: 900.0 });
    let end = top(&mut ui);
    let last = ui.rect(buttons[19]);
    assert!(last.y > 0.0 && last.y + last.h <= 100.0, "{last:?}");
    ui.event(button(false, 900.0));
    ui.event(Event::PointerMove { x: 96.0, y: 5.0 });
    assert_eq!(top(&mut ui), end);
    // Above it: there at once. No button was pressed on the way.
    ui.event(button(true, 3.0));
    ui.event(button(false, 3.0));
    assert_eq!(top(&mut ui), first);
    assert!(ui.take_actions().is_empty());
}

#[test]
fn asking_for_a_size_changes_nothing() {
    let picture = |asks: bool| {
        let mut ui = ui();
        let text = ui.paragraph("A text that needs more than one line when there is only a little room");
        ui.add(ui.root(), text);
        ui.layout(120.0, 200.0);
        if asks {
            ui.wanted_size();
            ui.height_for(30.0);
        }
        let mut pixels = vec![0; 120 * 200];
        ui.paint(&mut pixels, 120, 1.0);
        pixels
    };
    assert!(picture(true) == picture(false));
}

#[test]
fn text_wraps_to_the_width() {
    let mut ui = ui();
    let p = ui.paragraph("Several words that need more than one line in a narrow window");
    ui.add(ui.root(), p);
    ui.layout(1000.0, 100.0);
    let ((least, _), (best, one_line)) = ui.wanted_size();
    assert!(least < 100.0 && best > 300.0);
    let e = ui.entry("", "");
    ui.add(ui.root(), e);
    ui.layout(150.0, 400.0);
    assert!(ui.rect(e).y > one_line * 2.0, "{}", ui.dump());
}

#[test]
fn wrapped_text_fits_its_box() {
    let mut ui = ui();
    let (row, texts) = (ui.row(6.0), ui.column(0.0));
    let p = ui.paragraph("Several words that need more than one line in a narrow window");
    let (e, below) = (ui.entry("", ""), ui.text("Below"));
    ui.set_expand(texts, true, false);
    ui.add(texts, p);
    ui.add(row, texts);
    ui.add(row, e);
    ui.add(ui.root(), row);
    ui.add(ui.root(), below);
    // Sharing the width with the entry gives both parts of pixels.
    for width in 150..400 {
        ui.layout(width as f32, 900.0);
        let text = ui.rect(p);
        assert!(text.y + text.h <= ui.rect(below).y + 0.5, "at {width}: {}", ui.dump());
    }
}

#[test]
fn accessibility() {
    let mut ui = ui();
    let (s, v, e) = (ui.switch(true), ui.slider(0.0, 4.0, 1.0, 1.0), ui.entry("text", ""));
    let b = ui.button("Go");
    for (c, name) in [(s, "Dark"), (v, "Size"), (e, "Name")] {
        ui.set_label(c, name);
        ui.add(ui.root(), c);
    }
    ui.add(ui.root(), b);
    ui.set_enabled(b, false);
    ui.layout(200.0, 200.0);
    ui.focus(Some(s));
    let tree = ui.accessibility();
    let expected = "Window \"Test\"\nSwitch \"Dark\" on focused\nSlider \"Size\" 1\nTextInput \"Name\" \"text\"\nButton \"Go\" disabled\n";
    assert_eq!(describe(&tree), expected);
    let node = |name: &str| tree.nodes.iter().find(|(_, n)| n.label() == Some(name)).unwrap().0;
    let mut ask = |target_node: NodeId, action, data| {
        ui.accessibility_action(&ActionRequest { action, target_tree: TreeId::ROOT, target_node, data })
    };
    assert!(ask(node("Dark"), accesskit::Action::Click, None));
    assert!(ask(node("Size"), accesskit::Action::SetValue, Some(ActionData::NumericValue(f64::NAN))));
    assert!(ask(node("Size"), accesskit::Action::Increment, None));
    assert!(ask(node("Name"), accesskit::Action::SetValue, Some(ActionData::Value("new".into()))));
    assert!(!ask(node("Go"), accesskit::Action::Click, None));
    assert!(!ask(NodeId(u64::MAX), accesskit::Action::Click, None));
    assert_eq!((ui.is_on(s), ui.value(v), ui.text_of(e)), (false, 1.0, "new"));
}

#[test]
fn painting() {
    let mut ui = ui();
    ui.set_css(
        Origin::Theme,
        "window { background: #102030; border: none; border-radius: 10px }
         button { background: linear-gradient(to right, #000, #fff); margin: 20px; border-radius: 0; opacity: 0.5 }",
    );
    let b = ui.empty_button(Press::Click);
    ui.set_expand(b, false, true);
    ui.add(ui.root(), b);
    for scale in [1.0, 1.5, 2.0] {
        ui.layout(100.0, 80.0);
        let (w, h) = ((100.0 * scale) as usize, (80.0 * scale) as usize);
        let mut p = vec![1; w * h];
        ui.paint(&mut p, w, scale);
        assert!(!ui.needs_paint());
        let at = |x: f32, y: f32| p[(y * scale) as usize * w + (x * scale) as usize];
        assert_eq!((at(0.0, 0.0), at(50.0, 10.0)), (0, 0xff102030), "corner and background");
        // Half black or white over the window's color.
        let (left, right) = (at(20.5, 40.0), at(79.0, 40.0));
        assert!((left & 255) < 0x1c && (right & 255) > 0x94, "{left:x} {right:x}");
    }
    // Sizes that make no sense must not crash it.
    for (w, h) in [(1.0, 1.0), (0.0, 0.0), (3.0, 500.0)] {
        ui.layout(w, h);
        ui.paint(&mut vec![0; w as usize * h as usize], w as usize, 1.0);
    }
}

/// Anything the user does, in any order, on a window with everything in it.
#[test]
fn random_input_does_no_harm() {
    let mut ui = ui();
    let scroll = ui.scroll();
    let list = ui.column(3.0);
    ui.add(ui.root(), scroll);
    ui.add(scroll, list);
    let mut all = vec![];
    for i in 0..3 {
        let new = [
            ui.button("B"),
            ui.switch(i == 1),
            ui.slider(-1.0, 1.0, 0.3, 0.0),
            ui.entry("aשb", "?"),
            ui.empty_button(Press::Radio),
            ui.paragraph("some words שלום"),
        ];
        new.iter().for_each(|w| ui.add(list, *w));
        all.extend(new);
    }
    let texts = ["a", "é", "e\u{301}", "ש", "لا", "👨‍👩‍👧", "かな", " ", "\n", "", "\u{200f}", "\u{202e}", "1.5"];
    let keys = [
        Key::Tab,
        Key::Enter,
        Key::Space,
        Key::Backspace,
        Key::Delete,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Home,
        Key::End,
        Key::PageDown,
        Key::PageUp,
        Key::Letter('a'),
        Key::Letter('x'),
    ];
    let mut seed = 7u64;
    let mut pixels = vec![0; 150 * 200];
    for i in 0..30_000 {
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        let (x, y) = (random(170) as f32 - 10.0, random(220) as f32 - 10.0);
        match random(12) {
            0 | 1 => drop(ui.event(Event::Button { button: 1, pressed: random(2) == 0, x, y })),
            2 => drop(ui.event(Event::PointerMove { x, y })),
            3 => drop(ui.event(Event::Scroll { y: x })),
            4 | 5 => drop(ui.event(Event::Text(texts[random(texts.len())].into()))),
            6 => drop(ui.event(Event::Preedit(texts[random(texts.len())].into(), random(5)))),
            7 if random(20) == 0 => ui.set_enabled(all[random(all.len())], random(3) > 0),
            7 if random(20) == 0 => ui.set_visible(all[random(all.len())], random(3) > 0),
            7 if random(20) == 0 => ui.set_draggable(all[random(all.len())], random(3) == 0),
            7 if random(20) == 0 => ui.stop_drag(),
            7 if random(20) == 0 => ui.set_text(all[3], texts[random(texts.len())]),
            _ => {
                let held = ["", "S", "C", "CS"][random(4)];
                press(&mut ui, keys[random(keys.len())], held);
            }
        }
        if let Some(t) = ui.text_input() {
            assert!(t.text.is_char_boundary(t.selection.start) && t.text.is_char_boundary(t.selection.end));
        }
        if i % 5 == 0 {
            ui.layout(150.0, 200.0);
        }
        if i % 100 == 0 {
            ui.paint(&mut pixels, 150, 1.0);
            ui.accessibility();
        }
        ui.take_actions();
    }
}

#[test]
fn dragging() {
    let mut ui = ui();
    let button = ui.button("Move me");
    ui.add(ui.root(), button);
    ui.set_draggable(button, true);
    ui.layout(200.0, 40.0);
    let mut go = |events: &[Event]| {
        for e in events {
            ui.event(e.clone());
        }
        ui.take_actions()
    };
    let at = |x, y| Event::PointerMove { x, y };
    let button_at = |pressed, x, y| Event::Button { button: 1, pressed, x, y };
    // Hardly moved.
    assert_eq!(
        go(&[button_at(true, 20.0, 20.0), at(22.0, 21.0), button_at(false, 22.0, 21.0)]),
        [Action::Clicked(button)]
    );
    // Out of the window.
    let actions = go(&[button_at(true, 20.0, 20.0), at(-50.0, 90.0), button_at(false, -50.0, 90.0)]);
    assert_eq!(actions.first(), Some(&Action::Drag(button, -50.0, 90.0)));
    assert_eq!(actions.last(), Some(&Action::Drop(button, -50.0, 90.0)));
    ui.event(button_at(true, 20.0, 20.0));
    ui.event(at(60.0, 20.0));
    ui.stop_drag();
    ui.take_actions();
    ui.event(button_at(false, 60.0, 20.0));
    assert!(ui.take_actions().is_empty());
    // Beside every control, the menu is that of the window.
    ui.event(Event::Button { button: 3, pressed: true, x: 199.0, y: 300.0 });
    assert_eq!(ui.take_actions(), [Action::Menu(ui.root())]);
}

#[test]
fn moving_away_from_a_resting_pointer() {
    let mut ui = ui();
    assert!(ui.set_css(Origin::App, "button:hover { min-height: 80px }").is_empty());
    let list = ui.column(0.0);
    ui.add(ui.root(), list);
    let first = ui.empty_button(Press::Click);
    let inside = ui.text("1");
    ui.add(first, inside);
    ui.add(list, first);
    // Being under the pointer shows in the size.
    let large = |ui: &mut Ui, id: Id| {
        (0..2).for_each(|_| ui.layout(200.0, 400.0));
        ui.rect(id).h >= 80.0
    };
    assert!(!large(&mut ui, first));
    let (x, y) = middle(&ui, inside);
    ui.event(Event::PointerMove { x, y });
    assert!(large(&mut ui, first));
    // Another one takes its place.
    let second = ui.button("2");
    ui.add_at(list, second, 0);
    assert!(large(&mut ui, second) && !large(&mut ui, first));
    ui.remove(second);
    assert!(large(&mut ui, first));
    // What the pointer is on goes away, but not the button around it.
    ui.clear(first);
    ui.event(Event::PointerLeave);
    assert!(!large(&mut ui, first));
}

#[test]
fn picking_colors() {
    let mut ui = ui();
    let p = ui.color_picker(0x80_8080);
    ui.set_label(p, "Accent");
    ui.add(ui.root(), p);
    ui.layout(300.0, 300.0);
    let r = ui.rect(p);
    let button = |ui: &mut Ui, pressed, x, y| {
        ui.event(Event::Button { button: 1, pressed, x, y });
    };
    // The hue of gray can be chosen, though that is the same gray.
    button(&mut ui, true, r.x + r.w - 5.0, r.y + r.h / 2.0);
    // Beside the strip, it is still held.
    button(&mut ui, false, r.x, r.y + r.h / 2.0);
    assert_eq!((ui.color(p), ui.take_actions()), (0xff80_8080, vec![]));
    // The top right of the field is all of that hue: cyan.
    button(&mut ui, true, r.x + 100.0, r.y + 50.0);
    button(&mut ui, false, r.x + r.w - 29.0, r.y - 20.0);
    assert_eq!((ui.color(p), ui.take_actions()), (0xff00_ffff, vec![Action::Changed(p); 2]));
    // With the keys: a little darker, and more blue.
    press(&mut ui, Key::Down, "");
    press(&mut ui, Key::PageDown, "");
    assert_eq!(ui.color(p), 0xff00_e1fa);
    assert_eq!(ui.take_actions(), vec![Action::Changed(p); 2]);
    // The program sets it without being told.
    assert!(ui.set_color(p, 0xff_0000) && !ui.set_color(p, 0xffff_0000) && ui.take_actions().is_empty());

    let tree = ui.accessibility();
    assert!(describe(&tree).contains("ColorWell \"Accent\" \"#ff0000\" focused"), "{}", describe(&tree));
    let target_node = tree.nodes.iter().find(|(_, n)| n.label() == Some("Accent")).unwrap().0;
    let mut say = |text: &str| {
        let data = Some(ActionData::Value(text.into()));
        let action = accesskit::Action::SetValue;
        ui.accessibility_action(&ActionRequest { action, target_tree: TreeId::ROOT, target_node, data })
    };
    assert!(!say("red") && say("#0000ff"));
    assert_eq!((ui.color(p), ui.take_actions()), (0xff00_00ff, vec![Action::Changed(p)]));
}
