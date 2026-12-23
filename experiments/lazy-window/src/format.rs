// SPDX-License-Identifier: MIT
//! The layout data an app sends instead of pixels: a flat, versioned tree of
//! little-endian words in preorder, followed by its text. It holds layout
//! *rules*, not positions, so the receiver can lay it out at any size.
//!
//! `parse` reads hostile input. Everything after it may trust the result.

pub const MAGIC: u32 = 0x4b57_4e4c;
pub const VERSION: u32 = 1;
pub const MAX_NODES: usize = 10_000;
pub const MAX_DEPTH: usize = 64;
pub const MAX_TEXT: usize = 256 * 1024;
const WORDS: usize = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Column, Row, Label, Button, Image }

#[derive(Clone, Debug)]
pub struct Node {
    pub kind: Kind,
    /// Share of spare space along the parent's direction.
    pub grow: u8,
    pub radius: u8,
    pub center: bool,
    pub pad: u16,
    pub gap: u16,
    pub min: (u16, u16),
    /// ARGB; alpha 0 draws nothing.
    pub color: u32,
    pub text: String,
    pub image: (u32, u32),
    /// Index just past this node's last descendant.
    pub end: usize,
}

impl Node {
    pub fn new(kind: Kind) -> Self {
        Node { kind, grow: 0, radius: 0, center: false, pad: 0, gap: 0, min: (0, 0), color: 0,
               text: String::new(), image: (0, 0), end: 0 }
    }
}

/// Builds a scene in memory. `open` and `close` must balance.
#[derive(Default)]
pub struct Builder { nodes: Vec<Node>, stack: Vec<usize> }

impl Builder {
    pub fn open(&mut self, n: Node) { self.stack.push(self.nodes.len()); self.nodes.push(n); }
    pub fn close(&mut self) { let i = self.stack.pop().unwrap(); self.nodes[i].end = self.nodes.len(); }
    pub fn leaf(&mut self, n: Node) -> usize { self.open(n); self.close(); self.nodes.len() - 1 }
    pub fn finish(self) -> Vec<Node> { assert!(self.stack.is_empty()); self.nodes }
}

pub fn children(nodes: &[Node], i: usize) -> impl Iterator<Item = usize> + '_ {
    let mut c = i + 1;
    std::iter::from_fn(move || (c < nodes[i].end).then(|| { let now = c; c = nodes[c].end; now }))
}

pub fn encode(nodes: &[Node], version: u32) -> Vec<u8> {
    let mut words = vec![MAGIC, version, nodes.len() as u32, 0];
    let mut text = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let (a, b) = if n.kind == Kind::Image { n.image } else { (text.len() as u32, n.text.len() as u32) };
        text.extend_from_slice(n.text.as_bytes());
        words.extend([
            n.kind as u32 | (n.grow as u32) << 8 | (n.radius as u32) << 16 | (n.center as u32) << 24,
            children(nodes, i).count() as u32 | (n.pad as u32) << 16,
            n.gap as u32,
            n.min.0 as u32 | (n.min.1 as u32) << 16,
            n.color, a, b, 0,
        ]);
    }
    words[3] = text.len() as u32;
    let mut out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    out.extend(text);
    out
}

pub fn parse(bytes: &[u8], image_bytes: usize) -> Result<Vec<Node>, &'static str> {
    let word = |i: usize| bytes.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or("truncated");
    if word(0)? != MAGIC { return Err("not a scene"); }
    if word(1)? != VERSION { return Err("unknown version"); }
    let (count, text_len) = (word(2)? as usize, word(3)? as usize);
    if count == 0 || count > MAX_NODES { return Err("bad node count"); }
    if text_len > MAX_TEXT { return Err("too much text"); }
    let text_at = (4 + count * WORDS) * 4;
    if bytes.len() != text_at + text_len { return Err("wrong length"); }
    let text = std::str::from_utf8(&bytes[text_at..]).map_err(|_| "text is not UTF-8")?;

    let mut nodes: Vec<Node> = Vec::with_capacity(count);
    let mut open: Vec<(usize, u32)> = Vec::new(); // node, children still to come
    let mut used_text = 0;
    for i in 0..count {
        let w: Vec<u32> = (0..WORDS).map(|k| word(4 + i * WORDS + k)).collect::<Result<_, _>>()?;
        let kind = match w[0] & 0xff {
            0 => Kind::Column, 1 => Kind::Row, 2 => Kind::Label, 3 => Kind::Button, 4 => Kind::Image,
            _ => return Err("unknown node kind"),
        };
        if w[0] >> 24 > 1 || w[2] >> 16 != 0 || w[7] != 0 { return Err("reserved bits set"); }
        let mut n = Node::new(kind);
        n.grow = (w[0] >> 8) as u8;
        n.radius = (w[0] >> 16) as u8;
        n.center = w[0] >> 24 == 1;
        n.pad = (w[1] >> 16) as u16;
        n.gap = w[2] as u16;
        n.min = (w[3] as u16, (w[3] >> 16) as u16);
        n.color = w[4];
        let (a, b) = (w[5] as usize, w[6] as usize);
        if kind == Kind::Image {
            if a == 0 || b == 0 || a > 8192 || b > 8192 || a * b * 4 > image_bytes { return Err("image out of bounds"); }
            n.image = (w[5], w[6]);
        } else {
            // Many nodes may point at the same text, so limit the sum.
            used_text += b;
            if used_text > MAX_TEXT { return Err("too much text"); }
            n.text = a.checked_add(b).and_then(|e| text.get(a..e)).ok_or("text out of bounds")?.to_string();
        }
        match open.last_mut() {
            Some((_, left)) => *left -= 1,
            None if i > 0 => return Err("more than one root"),
            None => {}
        }
        let kids = w[1] & 0xffff;
        if kids > 0 && !matches!(kind, Kind::Column | Kind::Row) { return Err("leaf with children"); }
        if open.len() >= MAX_DEPTH { return Err("too deep"); }
        nodes.push(n);
        open.push((i, kids));
        while let Some(&(p, 0)) = open.last() {
            nodes[p].end = i + 1;
            open.pop();
        }
    }
    if !open.is_empty() { return Err("missing children"); }
    Ok(nodes)
}
