// SPDX-License-Identifier: MIT
//! CRUDE: this calls PipeWire's `wpctl` until there is a sound service of our own.
use std::process::Command;

const MOST: f64 = interface::sound::MOST;
/// By the numbers of `interface::sound::Device`
const TARGETS: [&str; 2] = ["@DEFAULT_AUDIO_SINK@", "@DEFAULT_AUDIO_SOURCE@"];

fn target(device: u32) -> &'static str {
    TARGETS[device as usize % TARGETS.len()]
}

fn set(device: u32, what: &str, to: &str) {
    match Command::new("wpctl").args([what, target(device), to]).status() {
        Ok(status) if status.success() => {}
        Ok(_) => eprintln!("sound: wpctl failed"),
        Err(e) => eprintln!("sound: can't run wpctl: {e}"),
    }
}

/// The percentage, and 1 if it is muted
pub fn read_volume(device: u32) -> Option<(u32, u32)> {
    let out = Command::new("wpctl").args(["get-volume", target(device)]).output().ok()?;
    out.status.success().then(|| parse(&String::from_utf8_lossy(&out.stdout)))?
}

pub fn set_volume(device: u32, percent: u32) {
    set(device, "set-volume", &format!("{percent}%"));
}

pub fn toggle_mute(device: u32) {
    set(device, "set-mute", "toggle");
}

/// `Volume: 0.40 [MUTED]`
fn parse(line: &str) -> Option<(u32, u32)> {
    let share = line.split_whitespace().nth(1)?.parse::<f64>().ok()?;
    Some(((share * 100.0).round().clamp(0.0, MOST) as u32, line.contains("[MUTED]") as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_wpctl_says() {
        assert_eq!(parse("Volume: 0.40\n"), Some((40, 0)));
        assert_eq!(parse("Volume: 1.05 [MUTED]\n"), Some((105, 1)));
        assert_eq!((parse(""), parse("Volume: x")), (None, None));
    }
}
