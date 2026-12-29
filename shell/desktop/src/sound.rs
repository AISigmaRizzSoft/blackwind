// SPDX-License-Identifier: MIT
//! How loud speakers and microphones are. Keeps what shows it up to date.
use crate::panels::Spot;
use crate::widgets::{views, Inside};
use crate::{Desktop, Menu};
use bw_app::sound::{Device, Slider, Volume};
use bw_app::{Action, Level, Shell};
use std::io::Result;
use std::time::{Duration, Instant};

/// How often to look whether something else has changed it, while that shows.
const LOOK: Duration = Duration::from_secs(5);

/// What it was when we looked last.
#[derive(Default)]
pub struct Sound {
    speaker: Option<Volume>,
    microphone: Option<Volume>,
    looked: Option<Instant>,
}

impl Sound {
    fn of(&mut self, device: Device) -> &mut Option<Volume> {
        match device {
            Device::Speaker => &mut self.speaker,
            Device::Microphone => &mut self.microphone,
        }
    }
}

impl Desktop {
    /// Those that show now
    fn sliders(&mut self) -> Vec<(u32, Slider)> {
        let mut all: Vec<_> = self.menu.iter().flat_map(|m| m.sliders.iter().map(|s| (m.window, *s))).collect();
        for (window, _, _, views) in views!(self) {
            all.extend(views.iter().filter_map(|v| match v.inside {
                Inside::Audio(slider) => Some((window, slider)),
                _ => None,
            }));
        }
        all
    }

    /// When to look again
    pub fn sound_due(&mut self) -> Option<Instant> {
        let looked = self.sound.looked?;
        (!self.sliders().is_empty()).then_some(looked + LOOK)
    }

    /// Look at what shows, and bring the sliders up to date.
    pub fn read_sound(&mut self) {
        let shown = self.sliders();
        for device in [Device::Speaker, Device::Microphone] {
            if shown.iter().any(|(_, s)| s.device == device) {
                *self.sound.of(device) = device.read();
            }
        }
        self.sound.looked = Some(Instant::now());
        self.show_sound(None);
    }

    /// Bring the sliders up to date, but for the one that is being moved.
    fn show_sound(&mut self, moving: Option<(u32, bw_app::Id)>) {
        let (speaker, microphone) = (self.sound.speaker, self.sound.microphone);
        let show = |s: &mut bw_app::Session, window: u32, slider: &mut Slider| {
            let volume = if slider.device == Device::Speaker { speaker } else { microphone };
            slider.show(s.ui(window), volume, moving == Some((window, slider.slider)));
        };
        if let Some(m) = &mut self.menu {
            m.sliders.iter_mut().for_each(|slider| show(&mut self.s, m.window, slider));
        }
        for (window, _, _, views) in views!(self) {
            for v in views {
                if let Inside::Audio(slider) = &mut v.inside {
                    show(&mut self.s, window, slider);
                }
            }
        }
    }

    /// True if it was about one of these sliders.
    pub fn sound_action(&mut self, window: u32, sliders: Vec<Slider>, action: &Action) -> Result<bool> {
        let ui = self.s.ui(window);
        let Some(slider) = sliders.iter().find(|s| s.act(ui, action)) else { return Ok(false) };
        let device = slider.device;
        // One that is being moved is right already.
        let moving = matches!(action, Action::Changed(_)).then_some((window, slider.slider));
        // What it really is now, which may still be muted.
        *self.sound.of(device) = device.read();
        self.show_sound(moving);
        Ok(true)
    }

    /// The popup with sliders.
    pub fn open_audio(&mut self, spot: Spot, devices: &[Device]) -> Result<()> {
        self.close_menu()?;
        let window = self.s.open("Sound", 1, 1)?;
        let ui = self.s.ui(window);
        ui.set_class(ui.root(), "menu", true);
        ui.set_class(ui.root(), "audio", true);
        let page = ui.column(8.0);
        ui.set_expand(page, true, true);
        let mut sliders = vec![];
        for device in devices {
            let (row, slider) = Slider::new(ui, *device, true);
            ui.add(page, row);
            sliders.push(slider);
        }
        ui.add(ui.root(), page);
        let (_, (w, h)) = ui.wanted_size();
        self.s.resize(window, w as u32, h as u32)?;
        let (x, y) = self.centered_corner(spot, (w as i32, h as i32));
        self.s.place(window, Shell { level: Level::Overlay, x, y, keyboard: true, hides: 0, held: false })?;
        self.menu = Some(Menu { window, entries: vec![], sliders });
        self.spot = spot;
        self.read_sound();
        Ok(())
    }
}
