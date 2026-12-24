// SPDX-License-Identifier: MIT
//! Sending and receiving what is pasted, without waiting for the other app.
use bwos::{Handle, Pipe, Wait};
use std::io::Result;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Someone who takes longer than this between two reads has forgotten about it.
const PATIENCE: Duration = Duration::from_secs(30);
const MAX_OUTGOING: usize = 64;

/// Data on its way to other apps.
#[derive(Default)]
pub struct Outgoing(Vec<Sending>);

struct Sending {
    to: Pipe,
    data: Rc<Vec<u8>>,
    at: usize,
    since: Instant,
}

impl Outgoing {
    pub fn send(&mut self, to: Handle, data: Rc<Vec<u8>>) {
        if let Ok(to) = Pipe::from_handle(to) {
            if self.0.len() == MAX_OUTGOING {
                self.0.remove(0);
            }
            self.0.push(Sending { to, data, at: 0, since: Instant::now() });
        }
        self.go_on();
    }

    /// Send as much as possible now.
    pub fn go_on(&mut self) {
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

    pub fn waits(&self) -> impl Iterator<Item = Wait<'_>> {
        self.0.iter().map(|s| Wait { source: &s.to, readable: false, writable: true })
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

    pub fn wait(&self) -> Wait<'_> {
        Wait::read(&self.from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn much_data_goes_through() {
        let data: Rc<Vec<u8>> = Rc::new((0..1_000_000).map(|i| (i % 251) as u8).collect());
        for limit in [usize::MAX, 70_000] {
            let mut out = Outgoing::default();
            let (mut to, handle) = Incoming::new(limit).unwrap();
            out.send(handle, data.clone());
            let mut got = vec![];
            while !to.go_on() {
                out.go_on();
                got.extend(to.take());
            }
            got.extend(to.take());
            assert!(got == data[..data.len().min(limit)]);
            drop(to);
            out.go_on();
            assert_eq!(out.waits().count(), 0);
        }
    }
}
