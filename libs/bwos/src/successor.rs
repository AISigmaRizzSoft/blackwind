// SPDX-License-Identifier: MIT
//! Going on as a newer version of the same program, with everything that is open.
//!
//! On Linux a process can run another program, and keep its number, its children and its open files. Others don't notice.
use crate::{Access, App, Handle, Process, SharedMemory};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const STATE_VAR: &str = "BW_STATE";
const TRIAL_VAR: &str = "BW_TRIAL";
/// Reading the state should take a fraction of this.
const TRIAL_TIME: Duration = Duration::from_secs(3);

static IS_TRIAL: AtomicBool = AtomicBool::new(false);

/// Whether this process only finds out if it could take over. The programs that it knows aren't its own then.
pub(crate) fn is_trial() -> bool {
    IS_TRIAL.load(Ordering::Relaxed)
}

/// What the version before this one has left.
pub struct Legacy {
    pub state: Vec<u8>,
    /// What [`become_next`] got as `large`
    pub large: Large,
    /// Only find out whether this version understands it, change nothing outside of this process, and call [`end_trial`].
    pub is_trial: bool,
}

/// Words that stay in the memory between both versions until somebody wants them
pub struct Large {
    memory: SharedMemory,
    first: usize,
}

impl Large {
    /// None if there aren't as many. In a trial they are all zero unless it needs them.
    pub fn read(&self, start: usize, count: usize, for_trial: bool) -> Option<Vec<u32>> {
        let end = start.checked_add(count)?;
        if end > self.memory.words() - self.first {
            return None;
        }
        let mut words = vec![0; count];
        if for_trial || !is_trial() {
            self.memory.copy_out(self.first + start, &mut words);
        }
        Some(words)
    }
}

/// Say whether this version could take over, and end without tidying up what belongs to the other one.
pub fn end_trial(result: std::result::Result<(), String>) -> ! {
    if let Err(e) = &result {
        eprintln!("this version can't take over: {e}");
    }
    std::process::exit(result.is_err() as i32)
}

/// Ask this first, before any other thread starts, and only once. None if this is a new start.
pub fn legacy() -> Option<Legacy> {
    let state = std::env::var(STATE_VAR).ok()?;
    let is_trial = std::env::var_os(TRIAL_VAR).is_some();
    // Not for the programs that this one starts.
    std::env::remove_var(STATE_VAR);
    std::env::remove_var(TRIAL_VAR);
    IS_TRIAL.store(is_trial, Ordering::Relaxed);
    let (number, length) = state.split_once(':')?;
    let (number, length): (RawFd, usize) = (number.parse().ok()?, length.parse().ok()?);
    // SAFETY: whoever set this variable has opened it for us.
    let memory = SharedMemory::open(unsafe { Handle::from_number(number.into()) }, Access::ReadOnly).ok()?;
    let first = length.div_ceil(4);
    if first > memory.words() {
        return None;
    }
    let mut words = vec![0; first];
    memory.copy_out(0, &mut words);
    let mut state: Vec<u8> = words.into_iter().flat_map(u32::to_le_bytes).collect();
    state.truncate(length);
    Some(Legacy { state, large: Large { memory, first }, is_trial })
}

/// Go on as this program, with the same arguments. It gets the state with [`legacy`], and these handles with the
/// numbers that they have here. First it has to say that it understands that. If it doesn't, or something else is
/// wrong, this returns and everything is as before. `large` is for much data, which isn't copied more than necessary.
pub fn become_next(program: &Path, state: &[u8], large: &[u32], handles: &[i64]) -> Error {
    try_next(program, state, large, handles).unwrap_or_else(|e| e)
}

/// What went wrong, before or during the last step.
fn try_next(program: &Path, state: &[u8], large: &[u32], handles: &[i64]) -> Result<Error> {
    let first = state.len().div_ceil(4);
    let memory = SharedMemory::create(((first + large.len()) * 4).max(1))?;
    let mut bytes = state.to_vec();
    bytes.resize(state.len().next_multiple_of(4), 0);
    memory.copy_in(0, &bytes.as_chunks().0.iter().map(|b| u32::from_le_bytes(*b)).collect::<Vec<_>>());
    memory.copy_in(first, large);
    let file = memory.handle()?;
    let mut open: Vec<RawFd> = handles.iter().map(|n| *n as RawFd).collect();
    open.push(file.number() as RawFd);
    let channel = std::env::var(crate::linux::CHANNEL_VAR).ok().and_then(|v| v.parse().ok());
    // It may be an old number if nobody gave us one.
    open.extend(channel.filter(|c| flags(*c).is_ok()));
    let command = || {
        let mut c = Command::new(program);
        c.args(std::env::args_os().skip(1)).env(STATE_VAR, format!("{}:{}", file.number(), state.len()));
        c
    };

    let mut trial = command();
    trial.env(TRIAL_VAR, "1").stdin(Stdio::null());
    let mine = open.clone();
    // SAFETY: it runs in the child only, and these are plain system calls.
    unsafe { trial.pre_exec(move || mine.iter().try_for_each(|fd| keep_open(*fd, true))) };
    let mut trial = trial.spawn()?;
    let end = Instant::now() + TRIAL_TIME;
    let result = loop {
        match trial.try_wait()? {
            Some(s) if s.success() => break Ok(()),
            Some(s) => break Err(Error::other(format!("{} refuses: {s}", program.display()))),
            None if Instant::now() > end => break Err(Error::other(format!("{} takes too long", program.display()))),
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    };
    if result.is_err() {
        let _ = trial.kill();
        let _ = trial.wait();
    }
    result?;

    let failed = match open.iter().try_for_each(|fd| keep_open(*fd, true)) {
        Ok(()) => command().exec(),
        Err(e) => e,
    };
    open.iter().for_each(|fd| _ = keep_open(*fd, false));
    Ok(failed)
}

fn flags(fd: RawFd) -> Result<i32> {
    // SAFETY: a plain question.
    match unsafe { libc::fcntl(fd, libc::F_GETFD) } {
        -1 => Err(Error::last_os_error()),
        f => Ok(f),
    }
}

/// Whether another program that runs in this process gets it.
fn keep_open(fd: RawFd, keep: bool) -> Result<()> {
    // SAFETY: as above.
    match unsafe { libc::fcntl(fd, libc::F_SETFD, if keep { 0 } else { libc::FD_CLOEXEC }) } {
        -1 => Err(Error::last_os_error()),
        _ => Ok(()),
    }
}

/// Handles from the version before this one, by the numbers that they had there.
pub struct Inherited(std::collections::BTreeMap<i64, Handle>);

impl Inherited {
    /// # Safety
    /// They have to be those that were given to [`become_next`], and this only happens once.
    pub unsafe fn new(numbers: impl IntoIterator<Item = i64>) -> Result<Inherited> {
        let mut all = std::collections::BTreeMap::new();
        for n in numbers {
            // Each of them once, or it would be closed twice.
            if let std::collections::btree_map::Entry::Vacant(place) = all.entry(n) {
                flags(n as RawFd)?;
                keep_open(n as RawFd, false)?;
                place.insert(unsafe { Handle::from_number(n) });
            }
        }
        Ok(Inherited(all))
    }

    pub fn take(&mut self, number: i64) -> Option<Handle> {
        self.0.remove(&number)
    }
}

impl Process {
    /// For [`Process::adopt`]: what the system calls it, and the number of its handle.
    pub fn numbers(&self) -> (i64, i64) {
        (self.id.into(), crate::number_of(self))
    }

    /// A program that the version before this one has started.
    pub fn adopt(id: i64, handle: Handle) -> Result<Process> {
        // More than one process could be meant otherwise.
        let id = i32::try_from(id).ok().filter(|i| *i > 1).ok_or(Error::other("bad process number"))?;
        Ok(Process { id, pidfd: handle.0, exit: None })
    }
}

impl App {
    /// For [`App::adopt`]: the numbers of its keeper, and that of the handle that says how the app ends.
    pub fn numbers(&self) -> ((i64, i64), Option<i64>) {
        let end = self.end.as_ref().filter(|_| self.exit.is_none());
        (self.keeper.numbers(), end.map(|e| e.as_raw_fd().into()))
    }

    /// How it has ended, as far as [`App::exit_code`] has found out.
    pub fn known_exit(&self) -> Option<i32> {
        self.exit
    }

    /// Its keeper, the handle that says how it ends, and the code if it has ended already. Without any of them, the
    /// process is the app itself.
    pub fn adopt(keeper: Process, end: Option<Handle>, exit: Option<i32>) -> App {
        App { keeper, end: end.map(|h| h.0), exit }
    }
}

/// Where the installed version of the program that is running here is now, which may be a newer one.
pub fn own_path() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?;
    // The system says this if the file that was started is gone.
    let name = path.file_name()?.to_str()?;
    Some(path.with_file_name(name.strip_suffix(" (deleted)").unwrap_or(name)))
}
