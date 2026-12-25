// SPDX-License-Identifier: MIT
//! Sending and receiving what is pasted, without waiting for the other app.
use bw_abi::Keepsake;
use bwos::{number_of, Handle, Pipe};
use std::io::Result;
use std::time::{Duration, Instant};

/// Someone who takes longer than this between two reads has forgotten about it.
const PATIENCE: Duration = Duration::from_secs(30);
const MAX_OUTGOING: usize = 64;

/// Data on its way to other apps.
#[derive(Default)]
pub struct Outgoing(Vec<Sending>);

struct Sending {
    to: Pipe,
    data: &'static [u8],
    _data: Keepsake,
    at: usize,
    since: Instant,
}

impl Outgoing {
    pub fn send_kept(&mut self, to: Handle, data: &[u8], keep: Keepsake) {
        // SAFETY: the interface crate gives us the owner of this, so that it stays until we drop that.
        let data = unsafe { std::mem::transmute::<&[u8], &'static [u8]>(data) };
        if let Ok(to) = Pipe::from_handle(to) {
            if self.0.len() == MAX_OUTGOING {
                self.0.remove(0);
            }
            self.0.push(Sending { to, data, _data: keep, at: 0, since: Instant::now() });
        }
        self.send_more();
    }

    /// Send as much as possible now.
    pub fn send_more(&mut self) {
        self.0.retain_mut(|s| {
            // Not everything at once, if somebody reads as fast as we write.
            for _ in 0..64 {
                if s.at == s.data.len() {
                    return false;
                }
                match s.to.write(&s.data[s.at..]) {
                    Ok(Some(n)) if n > 0 => (s.at, s.since) = (s.at + n, Instant::now()),
                    Ok(_) => return s.since.elapsed() < PATIENCE,
                    Err(_) => return false,
                }
            }
            true
        });
    }

    pub fn sources(&self) -> Vec<i64> {
        self.0.iter().map(|s| number_of(&s.to)).collect()
    }
}

/// Data on its way to us.
pub struct Incoming {
    from: Pipe,
    data: Vec<u8>,
    limit: usize,
}

impl Incoming {
    /// More than `limit` is cut off. The handle goes to whoever has the data.
    pub fn new(limit: usize) -> Result<(Incoming, Handle)> {
        let (from, to) = bwos::pipe()?;
        Ok((Incoming { from, data: vec![], limit }, to.into_handle()))
    }

    /// Read what is there. True once that was all.
    pub fn go_on(&mut self) -> bool {
        let mut part = [0; 65536];
        for _ in 0..64 {
            match self.from.read(&mut part) {
                Ok(Some(0)) | Err(_) => return true,
                Ok(Some(n)) => {
                    let n = n.min(self.limit - self.data.len());
                    self.data.extend(&part[..n]);
                    if self.data.len() == self.limit {
                        return true;
                    }
                }
                Ok(None) => return false,
            }
        }
        false
    }

    /// What has come since the last time.
    pub fn take(&mut self) -> Vec<u8> {
        self.limit -= self.data.len();
        std::mem::take(&mut self.data)
    }

    pub fn source(&self) -> i64 {
        number_of(&self.from)
    }
}
