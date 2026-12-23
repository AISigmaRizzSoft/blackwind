// SPDX-License-Identifier: MIT
//! Throwaway experiment: see README.md. Linux only.
pub mod compositor;
pub mod engine;
pub mod format;
pub mod sys;

/// Fixed-size messages: kind, then arguments.
pub type Msg = [u32; 8];
// compositor to app
pub const RESIZE: u32 = 1; // w, h
pub const CLICK: u32 = 2; // x, y, and the w, h the user was looking at
pub const STALL: u32 = 3; // milliseconds; simulates a busy app
pub const REFUSED: u32 = 4; // w, h; the scene was not accepted, send a buffer
// app to compositor
pub const SCENE: u32 = 10; // files: scene, image, and the font if it is new
pub const BUFFERS: u32 = 11; // files: two pixel buffers of MAX_W x MAX_H
pub const FRAME: u32 = 12; // buffer index, w, h

pub const MAX_W: usize = 3840;
pub const MAX_H: usize = 2160;
pub const BUFFER_BYTES: usize = MAX_W * MAX_H * 4;
