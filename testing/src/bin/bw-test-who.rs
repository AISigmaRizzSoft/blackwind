// SPDX-License-Identifier: MIT
//! Asks systemb which apps processes belong to. Used by test scenarios.
//!
//!     bw-test-who FOLDER FILE=ID:NAME...
//!
//! Each file in the folder has the number of a process, and this waits for it. `me` is this program itself, and `1` the
//! first process of all.
use bwbus::{map, until_session_ends, Bus};
use std::io::{Error, Result};
use std::path::Path;
use std::time::Duration;

fn number(folder: &Path, file: &str) -> i64 {
    loop {
        let text = std::fs::read_to_string(folder.join(file)).unwrap_or_default();
        match text.trim().parse() {
            Ok(n) if text.ends_with('\n') => return n,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let usage = || Error::other("usage: bw-test-who FOLDER FILE=ID:NAME...");
    let (folder, questions) = args.split_first().ok_or_else(usage)?;
    let mut bus = Bus::connect()?;
    for q in questions {
        let (file, expected) = q.split_once('=').ok_or_else(usage)?;
        let process = match file {
            "me" => std::process::id().into(),
            "1" => 1,
            _ => number(Path::new(folder), file),
        };
        let (answer, _) = bus.call("systemb", "who-is", map([("process", process.into())]), &[])?;
        let text = |k| answer.get(k).and_then(bwbus::Value::str).unwrap_or("?").to_string();
        let is = match file {
            // Whatever it is called on this computer.
            "1" => format!("{}:", text("id")),
            _ => format!("{}:{}", text("id"), text("name")),
        };
        if is != expected {
            return Err(Error::other(format!("{file} is {is}, not {expected}")));
        }
        println!("{file} is {is}, and runs {}", text("program"));
    }
    Ok(())
}

fn main() -> Result<()> {
    until_session_ends(run())
}
