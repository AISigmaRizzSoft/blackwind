// SPDX-License-Identifier: MIT
//! Tells the user when another version of BlackWind is installed, and what has come of an update. systemb does the work.
use super::*;

const OFTEN: Duration = Duration::from_secs(60);

pub struct Updates {
    /// When to look again. None once the user knows.
    due: Option<Instant>,
    /// An installer may still be working, so it has to be true twice.
    was_outdated: bool,
}

impl Default for Updates {
    fn default() -> Updates {
        Updates { due: Some(Instant::now() + OFTEN), was_outdated: false }
    }
}

/// What the user gets to read: a title and more.
fn report(kept: &[&str], failed: &str) -> (&'static str, String) {
    if !failed.is_empty() {
        let why = format!("Everything stays as it was. Log out to use the new version. The reason: {failed}");
        return ("BlackWind can't restart", why);
    }
    let rest = match kept {
        [] => "Everything runs as the installed version.".into(),
        _ => format!("These parts follow the next time you log in: {}.", kept.join(", ")),
    };
    ("BlackWind has restarted", rest)
}

impl Desktop {
    pub fn updates_due(&self) -> Option<Instant> {
        self.updates.due
    }

    pub fn look_for_update(&mut self) -> Result<()> {
        if self.updates.due.is_none_or(|t| t > Instant::now()) {
            return Ok(());
        }
        self.updates.due = Some(Instant::now() + OFTEN);
        let answer = soft(self.s.call("systemb", "is-outdated", map([])))?;
        let is_outdated = answer.is_some_and(|(a, _)| a.bool() == Some(true));
        if is_outdated && std::mem::replace(&mut self.updates.was_outdated, true) {
            self.updates.due = None;
            let how = "Choose Restart BlackWind in the ⋮ menu to use it. Your windows stay open.";
            return self.notify(None, "Another version of BlackWind is installed", how, 15);
        }
        self.updates.was_outdated = is_outdated;
        Ok(())
    }

    pub fn updated(&mut self, result: &Value) -> Result<()> {
        self.updates = Updates::default();
        let kept = result.get("kept").and_then(Value::list).unwrap_or_default();
        let kept: Vec<&str> = kept.iter().filter_map(Value::str).collect();
        let (title, body) = report(&kept, &text(result, "failed"));
        self.notify(None, title, &body, 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports() {
        assert_eq!(report(&[], ""), ("BlackWind has restarted", "Everything runs as the installed version.".into()));
        assert!(report(&["x11", "wayland"], "").1.ends_with("log in: x11, wayland."));
        assert!(report(&["compositor"], "no room").1.ends_with("The reason: no room"));
    }
}
