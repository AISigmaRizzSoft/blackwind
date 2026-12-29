// SPDX-License-Identifier: MIT
//! Which app a process belongs to.
use crate::{App, Broker};
use std::path::Path;

/// What is known about a process.
#[derive(Debug, Default, PartialEq)]
pub struct Identity {
    /// Of the app. Empty if the process isn't from this session.
    pub id: String,
    /// What the user knows it by
    pub name: String,
    /// The file that the process runs. May be empty.
    pub program: String,
}

/// After an update, the file that runs is gone, and the system says so in its name.
pub fn file_of(process: u32) -> String {
    let file = bwos::program_of(process).and_then(|p| Some(p.to_str()?.to_string())).unwrap_or_default();
    file.strip_suffix(" (deleted)").unwrap_or(&file).into()
}

/// The last part of a path
fn name_of(file: &str) -> &str {
    Path::new(file).file_name().and_then(|n| n.to_str()).unwrap_or(file)
}

impl Broker {
    fn app(&self, id: &str) -> Option<&App> {
        self.offers.values().flatten().find(|a| a.id == id)
    }

    /// The app that only consists of this program.
    fn app_with(&self, program: &str) -> Option<&App> {
        self.offers.values().flatten().find(|a| !program.is_empty() && a.program == program)
    }

    /// For an id or the name of a package, if it is in the list
    pub fn name_of_app(&self, id: &str) -> Option<String> {
        let own = self.programs.get(id).and_then(|p| p.launcher.clone());
        own.or_else(|| self.app(id).map(|a| a.name.clone()))
    }

    /// Who this process itself is, not looking at what has started it.
    pub fn is_one(&self, process: u32) -> Option<(String, String)> {
        if let Some((name, _)) =
            self.runtime.iter().find(|(_, r)| r.process.as_ref().is_some_and(|p| p.number() == process))
        {
            let launcher = self.programs[name].launcher.clone();
            return Some((name.clone(), launcher.unwrap_or_else(|| name_of(&file_of(process)).into())));
        }
        if let Some((id, _)) = self.running.iter().find(|(_, a)| a.number() == process) {
            // What is only a way to open something in another app is that one.
            let id = self.stays_as(id);
            // Without an entry in the list, it was a command.
            let command = || (id.into(), name_of(id.strip_prefix("command:").unwrap_or(id)).into());
            return Some(self.app(id).map_or_else(command, |a| (a.id.clone(), a.name.clone())));
        }
        if let Some(s) = self.services.iter().find(|s| s.process.number() == process) {
            return Some((s.id.clone(), s.id.clone()));
        }
        // Their entries have the names of the packages.
        if let Some(package) = bwos::package_of(process) {
            let name = self.name_of_app(&package).unwrap_or_else(|| package.clone());
            return Some((package, name));
        }
        self.app_with(&file_of(process)).map(|a| (a.id.clone(), a.name.clone()))
    }

    pub fn who_is(&self, process: u32) -> Identity {
        let program = file_of(process);
        let mut all = std::iter::once(process).chain(bwos::starters_of(process));
        // Another session may run in a window of this one, or the other way round. The nearest counts.
        match all.find_map(|p| self.is_one(p)) {
            Some((id, name)) => Identity { id, name, program },
            None => Identity { id: String::new(), name: name_of(&program).into(), program },
        }
    }
}
