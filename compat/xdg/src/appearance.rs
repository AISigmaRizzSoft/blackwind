// SPDX-License-Identifier: MIT
//! How apps should look (`org.freedesktop.appearance`): dark or light, the accent, and what
//! else there is. Apps read it through the settings portal, and hear when it changes.
use bw_app::{settings, Settings};
use dbus_messages::Writer;

pub const NAMESPACE: &str = "org.freedesktop.appearance";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Setting {
    Number(u32),
    /// Red, green and blue from 0 to 1
    Color([f64; 3]),
}

impl Setting {
    pub fn kind(self) -> &'static str {
        match self {
            Setting::Number(_) => "u",
            Setting::Color(_) => "(ddd)",
        }
    }

    pub fn write(self, w: Writer) -> Writer {
        match self {
            Setting::Number(n) => w.u32(n),
            Setting::Color([r, g, b]) => w.structure().f64(r).f64(g).f64(b),
        }
    }
}

/// What the settings of an app depend on, to see what is different.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    dark: bool,
    accent: String,
}

bw_abi::keep!(struct Look { dark, accent });

impl Look {
    pub fn load() -> Look {
        let Settings { dark, accent, .. } = Settings::load();
        Look { dark, accent }
    }

    pub fn all(&self) -> [(&'static str, Setting); 4] {
        [
            ("color-scheme", Setting::Number(if self.dark { 1 } else { 2 })),
            ("accent-color", Setting::Color(color(&self.accent))),
            // No preference. We have no settings for these yet.
            ("contrast", Setting::Number(0)),
            ("reduced-motion", Setting::Number(0)),
        ]
    }

    pub fn get(&self, key: &str) -> Option<Setting> {
        self.all().into_iter().find(|(k, _)| *k == key).map(|(_, s)| s)
    }

    /// Those that aren't like before.
    pub fn changes(&self, before: &Look) -> Vec<(&'static str, Setting)> {
        self.all().into_iter().zip(before.all()).filter(|(new, old)| new != old).map(|(new, _)| new).collect()
    }
}

fn color(accent: &str) -> [f64; 3] {
    let known = settings::ACCENTS.iter().find(|(name, _)| *name == accent).map(|(_, color)| color.to_string());
    let hex = known.or_else(|| settings::custom_accent(accent)).unwrap_or_else(|| settings::ACCENTS[0].1.into());
    [1, 3, 5].map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or(0) as f64 / 255.0)
}

/// Whether an app that asks for these namespaces wants this one. `a.*` stands for all in `a`.
pub fn is_wanted(requested: &[String]) -> bool {
    let fits = |name: &String| match name.strip_suffix(".*") {
        Some(prefix) => NAMESPACE.strip_prefix(prefix).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')),
        None => name.is_empty() || name == NAMESPACE,
    };
    requested.is_empty() || requested.iter().any(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespaces() {
        for good in ["", NAMESPACE, "org.freedesktop.appearance.*", "org.freedesktop.*"] {
            assert!(is_wanted(&[good.into()]), "{good}");
        }
        assert!(is_wanted(&[]) && is_wanted(&["org.gnome.*".into(), NAMESPACE.into()]));
        for bad in ["org.freedesktop.portal.*", "org.freedesktop", "org.free.*"] {
            assert!(!is_wanted(&[bad.into()]), "{bad}");
        }
    }

    #[test]
    fn changes() {
        let look = |dark, accent: &str| Look { dark, accent: accent.into() };
        let old = look(true, "violet");
        assert_eq!(old.changes(&old), []);
        assert_eq!(look(false, "violet").changes(&old), [("color-scheme", Setting::Number(2))]);
        assert_eq!(look(true, "#FF0000").changes(&old), [("accent-color", Setting::Color([1.0, 0.0, 0.0]))]);
        // Another name for the same color
        assert_eq!(look(true, "#8b6cff").changes(&old), []);
        assert_eq!((old.get("contrast"), old.get("future")), (Some(Setting::Number(0)), None));
    }
}
