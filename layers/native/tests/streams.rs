// SPDX-License-Identifier: MIT
use bw_native::{Incoming, Outgoing};
use std::rc::Rc;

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
