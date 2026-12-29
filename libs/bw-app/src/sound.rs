// SPDX-License-Identifier: MIT
//! How loud speakers and microphones are, and the widget that changes it.
use crate::symbols::Symbol;
use crate::widgets::{read_volume, set_volume, toggle_mute};
use knight::{Action, Align, Id, Press, Ui};

/// In percent. More than 100 is louder than it was recorded.
pub const MOST: f64 = 150.0;
/// How large the symbol is
const SIZE: f32 = 18.0;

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

/// What a slider is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Percent(u32),
    ToggleMute,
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

    /// How loud it is now. None if there is no such device.
    pub fn read(self) -> Option<Volume> {
        read_volume(self as u32).map(|(percent, muted)| Volume { percent: percent as u8, muted: muted != 0 })
    }

    /// Like reading, this waits for another program.
    pub fn apply(self, change: Change) {
        match change {
            Change::Percent(percent) => set_volume(self as u32, percent),
            Change::ToggleMute => toggle_mute(self as u32),
        }
    }
}

/// Sets how loud something is.
#[derive(Clone, Copy)]
pub struct Slider {
    pub device: Device,
    pub slider: Id,
    /// The button that turns it off and on, and the symbol on it.
    mute: Id,
    symbol: Id,
    /// Says how loud it is, if there is room.
    label: Option<Id>,
    /// What it shows now
    shown: Option<Volume>,
}

impl Slider {
    /// A button to mute it, the slider, and how loud it is. Returns what holds them.
    pub fn new(ui: &mut Ui, device: Device, with_label: bool) -> (Id, Slider) {
        let row = ui.row(8.0);
        ui.set_class(row, "volume", true);
        let mute = ui.empty_button(Press::Click);
        ui.set_class(mute, "mute", true);
        let symbol = device.symbol(false).show(ui, SIZE);
        ui.add(mute, symbol);
        ui.add(row, mute);
        let slider = ui.slider(0.0, 150.0, 1.0, 0.0);
        ui.set_label(slider, device.name());
        // Among others on a panel, it is only as long as it has to be.
        ui.set_expand(slider, with_label, false);
        ui.set_align(slider, Align::Fill, Align::Center);
        ui.add(row, slider);
        let label = with_label.then(|| {
            let label = ui.text("");
            ui.set_class(label, "percent", true);
            ui.set_align(label, Align::Fill, Align::Center);
            ui.add(row, label);
            label
        });
        let mut new = Slider { device, slider, mute, symbol, label, shown: Some(Volume { percent: 0, muted: true }) };
        new.show(ui, None, false);
        (row, new)
    }

    /// Bring it up to date. While it is being moved, it is right already.
    pub fn show(&mut self, ui: &mut Ui, volume: Option<Volume>, moving: bool) {
        if self.shown == volume {
            return;
        }
        self.shown = volume;
        let muted = volume.is_some_and(|v| v.muted);
        ui.remove(self.symbol);
        self.symbol = self.device.symbol(muted).show(ui, SIZE);
        ui.add(self.mute, self.symbol);
        let what = if muted { "Turn on" } else { "Turn off" };
        ui.set_label(self.mute, &format!("{what}: {}", self.device.name()));
        ui.set_enabled(self.mute, volume.is_some());
        ui.set_enabled(self.slider, volume.is_some());
        ui.set_class(self.slider, "muted", muted);
        if let Some(v) = volume.filter(|_| !moving) {
            ui.set_value(self.slider, v.percent as f64);
        }
        if let Some(label) = self.label {
            let text = volume.map_or("None".into(), |v| if v.muted { "Off".into() } else { format!("{}%", v.percent) });
            ui.set_text(label, &text);
        }
    }

    /// Whether an action was about this one. If so, it did what the user wants already, and the device may be
    /// different.
    pub fn act(&self, ui: &Ui, action: &Action) -> bool {
        self.change(ui, action).map(|c| self.device.apply(c)).is_some()
    }

    /// What an action on this one asks for, for those who can't wait until it is done.
    pub fn change(&self, ui: &Ui, action: &Action) -> Option<Change> {
        match action {
            Action::Changed(id) if *id == self.slider => {
                Some(Change::Percent(ui.value(*id).round().clamp(0.0, MOST) as u32))
            }
            Action::Clicked(id) if *id == self.mute => Some(Change::ToggleMute),
            _ => None,
        }
    }
}
