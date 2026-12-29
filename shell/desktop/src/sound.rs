// SPDX-License-Identifier: MIT
//! How loud speakers and microphones are. CRUDE: this calls PipeWire's `wpctl` until there is a sound service of our own.
use crate::panels::Spot;
use crate::symbols::Symbol;
use crate::widgets::{views, Inside, Slider};
use crate::{Desktop, Menu};
use bw_app::{Action, Level, Shell};
use std::io::Result;
use std::process::Command;
use std::time::{Duration, Instant};

/// How often to look whether something else has changed it, while that shows.
const LOOK: Duration = Duration::from_secs(5);
const MOST: f64 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Device {
    Speaker,
    Microphone,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// What it was when we looked last.
#[derive(Default)]
pub struct Sound {
    speaker: Option<Volume>,
    microphone: Option<Volume>,
    looked: Option<Instant>,
}

impl Device {
    pub fn name(self) -> &'static str {
        match self {
            Device::Speaker => "Speaker",
            Device::Microphone => "Microphone",
        }
    }

    pub fn symbol(self, muted: bool) -> Symbol {
        match (self, muted) {
            (Device::Speaker, false) => Symbol::Speaker,
            (Device::Speaker, true) => Symbol::SpeakerOff,
            (Device::Microphone, false) => Symbol::Microphone,
            (Device::Microphone, true) => Symbol::MicrophoneOff,
        }
    }

    /// As `wpctl` calls it
    fn target(self) -> &'static str {
        match self {
            Device::Speaker => "@DEFAULT_AUDIO_SINK@",
            Device::Microphone => "@DEFAULT_AUDIO_SOURCE@",
        }
    }

    fn read(self) -> Option<Volume> {
        let out = Command::new("wpctl").args(["get-volume", self.target()]).output().ok()?;
        out.status.success().then(|| parse(&String::from_utf8_lossy(&out.stdout)))?
    }

    fn set(self, what: &str, to: &str) {
        match Command::new("wpctl").args([what, self.target(), to]).status() {
            Ok(status) if status.success() => {}
            Ok(_) => eprintln!("shell: wpctl failed"),
            Err(e) => eprintln!("shell: can't run wpctl: {e}"),
        }
    }
}

/// `Volume: 0.40 [MUTED]`
fn parse(line: &str) -> Option<Volume> {
    let share = line.split_whitespace().nth(1)?.parse::<f64>().ok()?;
    Some(Volume { percent: (share * 100.0).round().clamp(0.0, MOST) as u8, muted: line.contains("[MUTED]") })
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
        let (device, moving) = match action {
            Action::Changed(id) => {
                let Some(s) = sliders.iter().find(|s| s.slider == *id) else { return Ok(false) };
                let percent = self.s.ui(window).value(*id).round().clamp(0.0, MOST);
                s.device.set("set-volume", &format!("{percent}%"));
                (s.device, Some((window, *id)))
            }
            Action::Clicked(id) => {
                let Some(s) = sliders.iter().find(|s| s.is_mute(*id)) else { return Ok(false) };
                s.device.set("set-mute", "toggle");
                (s.device, None)
            }
            _ => return Ok(false),
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_wpctl_says() {
        assert_eq!(parse("Volume: 0.40\n"), Some(Volume { percent: 40, muted: false }));
        assert_eq!(parse("Volume: 1.05 [MUTED]\n"), Some(Volume { percent: 105, muted: true }));
        assert_eq!((parse(""), parse("Volume: x")), (None, None));
    }
}
