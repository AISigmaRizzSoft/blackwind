// SPDX-License-Identifier: MIT
//! Title bars for apps that don't draw their own, for interface layers.
use crate::settings::{css, load, theme_css};
use interface::titlebar::{Button, Used};
use knight::{Action, Align, Event, Fonts, Id, Origin, Ui};
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// How title bars look.
pub struct Look {
    fonts: Fonts,
    css: String,
    theme: String,
}

const CSS: &str = "
window { background: transparent; border: none; padding: 0 }
.headerbar { padding: 3px 5px 3px 14px; min-height: 28px; border-radius: 12px 12px 0 0 }
window.maximized .headerbar { border-radius: 0 }
.headerbar button { background: transparent; border-radius: 13px; padding: 0; min-width: 26px; min-height: 26px }
.headerbar button:hover { background: @control }
.headerbar button.close:hover { background: #d43c4a; color: white }
";

impl Look {
    pub fn new(fonts: Fonts) -> Look {
        let settings = load();
        Look { fonts, css: css(&settings) + CSS, theme: theme_css(&settings) }
    }
}

pub struct TitleBar {
    ui: Ui,
    title: Id,
    buttons: Vec<(Button, Id)>,
    pub height: i32,
    /// The last press on the bar itself.
    pressed: Option<Instant>,
    /// Whether the button that is down went down here.
    holds: bool,
    /// As it was last drawn
    width: i32,
}

impl TitleBar {
    /// With these buttons, and as high as given, or as it wants to be.
    pub fn new(look: &Look, title: &str, buttons: &[Button], height: Option<i32>) -> TitleBar {
        let mut ui = Ui::new(look.fonts.clone(), title);
        let mut css = look.css.clone();
        if let Some(h) = height {
            let (inside, side, pad) = ((h - 6).max(1), (h - 7).clamp(1, 26), ((h - 26) / 2).clamp(0, 3));
            css += &format!(
                ".headerbar {{ padding: {pad}px 5px {pad}px 14px; min-height: {inside}px }}
                .headerbar button {{ min-width: {side}px; min-height: {side}px; border-radius: {}px }}",
                side / 2
            );
        }
        for p in ui.set_css(Origin::App, &css).into_iter().chain(ui.set_css(Origin::Theme, &look.theme)) {
            eprintln!("title bar: {p}");
        }
        let bar = ui.row(2.0);
        ui.set_class(bar, "headerbar", true);
        ui.set_expand(bar, true, height.is_some());
        let label = ui.short_text(title);
        ui.set_expand(label, true, false);
        ui.set_align(label, Align::Start, Align::Center);
        ui.add(bar, label);
        let mut add = |button: Button| {
            let (text, name, class) = match button {
                Button::Minimize => ("–", "Minimize", "minimize"),
                Button::Maximize => ("□", "Maximize", "maximize"),
                Button::Close => ("×", "Close", "close"),
            };
            let b = ui.button(text);
            ui.set_label(b, name);
            ui.set_class(b, class, true);
            ui.set_align(b, Align::Center, Align::Center);
            ui.add(bar, b);
            (button, b)
        };
        let buttons = buttons.iter().map(|b| add(*b)).collect();
        let root = ui.root();
        ui.add(root, bar);
        let height = height.unwrap_or_else(|| ui.height_for(400.0).ceil() as i32).clamp(1, 200);
        TitleBar { ui, title: label, buttons, height, pressed: None, holds: false, width: 0 }
    }

    pub fn holds(&self) -> bool {
        self.holds
    }

    pub fn set_holds(&mut self, on: bool) {
        self.holds = on;
    }

    pub fn needs_paint(&self) -> bool {
        self.ui.needs_paint()
    }

    pub fn set_title(&mut self, title: &str) {
        self.ui.set_text(self.title, title);
    }

    pub fn set_maximized(&mut self, on: bool) {
        let root = self.ui.root();
        self.ui.set_class(root, "maximized", on);
    }

    /// The pointer is here, or somewhere else.
    pub fn point(&mut self, at: Option<(i32, i32)>) {
        self.ui.event(match at {
            Some((x, y)) => Event::PointerMove { x: x as f32, y: y as f32 },
            None => Event::PointerLeave,
        });
        // Without this, it doesn't know that something looks different.
        if self.width > 0 {
            self.ui.layout(self.width as f32, self.height as f32);
        }
    }

    /// Whether a point is on one of the buttons.
    pub fn is_button(&self, x: i32, y: i32) -> bool {
        let on = self.ui.control_at(x as f32, y as f32);
        self.buttons.iter().any(|(_, id)| on == Some(*id))
    }

    pub fn press(&mut self, button: u32, pressed: bool, x: i32, y: i32) -> Vec<Used> {
        self.holds = pressed;
        self.ui.event(Event::Button { button, pressed, x: x as f32 + 0.5, y: y as f32 + 0.5 });
        let mut used = vec![];
        for a in self.ui.take_actions() {
            match a {
                Action::Clicked(id) => used.extend(self.buttons.iter().find(|b| b.1 == id).map(|b| Used::Button(b.0))),
                Action::MoveWindow => {
                    self.holds = false;
                    let twice = self.pressed.replace(Instant::now()).is_some_and(|p| p.elapsed() < DOUBLE_CLICK);
                    if twice {
                        self.pressed = None;
                    }
                    used.push(if twice { Used::Twice } else { Used::Move });
                }
                _ => {}
            }
        }
        used
    }

    /// Draw at this width, `width * height` pixels.
    pub fn draw(&mut self, width: i32, active: bool) -> Vec<u32> {
        self.width = width;
        self.ui.event(Event::WindowFocus(active));
        self.ui.layout(width as f32, self.height as f32);
        let mut bar = vec![0; (width * self.height) as usize];
        self.ui.paint(&mut bar, width as usize, 1.0);
        bar
    }
}
