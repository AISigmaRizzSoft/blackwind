// SPDX-License-Identifier: MIT
//! For programs that read files which may want to harm them.
use std::io::{Error, ErrorKind, Result};

/// From now on this program can only use what it has already open, this much memory in bytes and this much of the
/// processor's time in seconds. It is ended at once if it tries anything else, even if someone else's code runs in it.
/// There is no way back.
pub fn confine(memory: u64, seconds: u64) -> Result<()> {
    let limits =
        [(libc::RLIMIT_AS, memory), (libc::RLIMIT_CPU, seconds), (libc::RLIMIT_CORE, 0), (libc::RLIMIT_FSIZE, 0)];
    for (what, most) in limits {
        let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
        // SAFETY: it only reads the limit.
        if unsafe { libc::setrlimit(what, &limit) } != 0 {
            return Err(Error::last_os_error());
        }
    }
    only_calls()
}

/// Calls to the system that need nothing but memory and open files.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn only_calls() -> Result<()> {
    // Of audit.h, which says what the numbers of the calls mean
    #[cfg(target_arch = "x86_64")]
    const MACHINE: u32 = 0xc000_003e;
    #[cfg(target_arch = "aarch64")]
    const MACHINE: u32 = 0xc000_00b7;
    const ALLOWED: [libc::c_long; 18] = [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_sigaltstack,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_clock_gettime,
        libc::SYS_getrandom,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];
    let step = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter { code: code as u16, jt, jf, k };
    let load = libc::BPF_LD | libc::BPF_W | libc::BPF_ABS;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let end = libc::BPF_RET | libc::BPF_K;
    // The machine is at 4 and the number of the call at 0 of `seccomp_data`.
    let mut steps =
        vec![step(load, 0, 0, 4), step(equal, 1, 0, MACHINE), step(end, 0, 0, libc::SECCOMP_RET_KILL_PROCESS)];
    steps.push(step(load, 0, 0, 0));
    for call in ALLOWED {
        steps.push(step(equal, 0, 1, call as u32));
        steps.push(step(end, 0, 0, libc::SECCOMP_RET_ALLOW));
    }
    steps.push(step(end, 0, 0, libc::SECCOMP_RET_KILL_PROCESS));
    let filter = libc::sock_fprog { len: steps.len() as u16, filter: steps.as_mut_ptr() };
    // SAFETY: the filter lives until both calls are done, and the kernel copies it.
    unsafe {
        if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &raw const filter) != 0
        {
            return Err(Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn only_calls() -> Result<()> {
    Err(Error::new(ErrorKind::Unsupported, "programs can't be confined on this kind of processor yet"))
}

/// One of our own programs, next to the one that runs
pub fn program(name: &str) -> Result<std::path::PathBuf> {
    let here = std::env::current_exe()?;
    // Tests are one folder further down.
    let places = here.ancestors().skip(1).take(2).map(|f| f.join(name)).find(|p| p.is_file());
    places.ok_or_else(|| Error::new(ErrorKind::NotFound, format!("{name} is missing")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;

    /// What the confined copy of this test does
    #[test]
    #[ignore]
    fn inside() {
        let Ok(what) = std::env::var("BWOS_TEST_CONFINED") else { return };
        confine(1 << 30, 2).unwrap();
        match &*what {
            "nothing" => {}
            "file" => drop(std::fs::File::open("/etc/passwd")),
            "network" => drop(std::net::TcpListener::bind("127.0.0.1:0")),
            "program" => drop(Command::new("/bin/true").status()),
            "memory" => drop(std::hint::black_box(vec![1_u8; 2 << 30])),
            "time" => loop {
                std::hint::spin_loop();
            },
            _ => unreachable!(),
        }
        // The test's own end needs more than is allowed.
        unsafe { libc::_exit(0) }
    }

    #[test]
    fn nothing_gets_out() {
        let start = |what: &str| {
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.args(["--exact", "confine::tests::inside", "--ignored", "--test-threads=1"]);
            c.env("BWOS_TEST_CONFINED", what).output().unwrap().status
        };
        assert!(start("nothing").success());
        for what in ["file", "network", "program"] {
            assert_eq!(start(what).signal(), Some(libc::SIGSYS), "{what}");
        }
        assert!(!start("memory").success());
        let signal = start("time").signal();
        assert!([Some(libc::SIGXCPU), Some(libc::SIGKILL)].contains(&signal), "{signal:?}");
    }
}
