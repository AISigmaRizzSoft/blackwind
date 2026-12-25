// SPDX-License-Identifier: MIT
//! Which app Super+Enter starts.
use super::*;

/// If the user hasn't chosen one, the first of these that is there.
const KNOWN: [&str; 12] = [
    "foot",
    "kitty",
    "alacritty",
    "ghostty",
    "wezterm",
    "cosmicterm",
    "ptyxis",
    "konsole",
    "gnome-terminal",
    "xfce4-terminal",
    "terminal",
    "xterm",
];

/// By its id, the last part of that as in `org.kde.konsole`, or its name.
fn find<'a>(apps: &'a [App], wanted: &str) -> Option<&'a App> {
    let is = |text: &str| text.eq_ignore_ascii_case(wanted);
    let by_id = apps.iter().find(|a| is(&a.id));
    let by_part = || apps.iter().find(|a| is(a.id.rsplit('.').next().unwrap_or_default()));
    by_id.or_else(by_part).or_else(|| apps.iter().find(|a| is(&a.name)))
}

fn choose<'a>(apps: &'a [App], wanted: &str) -> Option<&'a App> {
    match wanted.trim() {
        "" => KNOWN.iter().find_map(|k| find(apps, k)),
        wanted => find(apps, wanted),
    }
}

impl Desktop {
    pub fn start_terminal(&mut self) -> Result<()> {
        let wanted = self.s.settings().terminal.clone();
        if let Some(id) = choose(&self.apps, &wanted).map(|a| a.id.clone()) {
            return self.start(&id);
        }
        let why = match wanted.trim() {
            "" => "None was found. Type the name of yours in the settings, under Session.".into(),
            wanted => format!("The launcher has no app called {wanted}. Settings, Session says which one to start."),
        };
        self.notify(None, "Can't start a terminal", &why, 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen() {
        let app = |id: &str, name: &str| App { id: id.into(), name: name.into(), icon: String::new(), single: false };
        let apps = [app("foot-server", "Foot Server"), app("org.kde.konsole", "Konsole"), app("Alacritty", "My shell")];
        let id = |wanted| choose(&apps, wanted).map(|a| &a.id[..]);
        assert_eq!(id(""), Some("Alacritty"));
        assert_eq!(id(" konsole "), Some("org.kde.konsole"));
        assert_eq!(id("org.kde.Konsole"), Some("org.kde.konsole"));
        assert_eq!(id("my shell"), Some("Alacritty"));
        assert_eq!(id("foot"), None);
        assert!(choose(&apps[..1], "").is_none());
    }
}
