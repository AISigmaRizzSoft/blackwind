// SPDX-License-Identifier: MIT
//! libknight's engine: a tree of widgets, styled with CSS, laid out, drawn, and
//! driven by input events.
//!
//! It knows nothing about windows or operating systems. Whoever embeds it
//! passes in events and shows the pixels. The GTK and Qt interfaces will sit on
//! top of this, so it follows neither toolkit.
//!
//! Only `libknight.so` contains it. Programs use the crate `knight`, which has the types that both share.
//!
//! ```no_run
//! use knight_engine::*;
//! let mut ui = Ui::new(Fonts::installed(), "Example");
//! let button = ui.button("Press me");
//! ui.add(ui.root(), button);
//! ui.layout(200.0, 100.0);
//! let r = ui.rect(button);
//! for pressed in [true, false] {
//!     ui.event(Event::Button { button: 1, pressed, x: r.x + 5.0, y: r.y + 5.0 });
//! }
//! assert_eq!(ui.take_actions(), [Action::Clicked(button)]);
//! ```
mod access;
mod colors;
pub mod css;
mod driven;
mod input;
mod layout;
mod paint;
pub mod style;
mod tree;
mod unity;

pub use access::describe;
pub use accesskit;
pub use bwtext::abi::ready;
pub use bwtext::{Cut, Fonts, Span, Underline};
pub use css::{Problem, States};
pub use driven::{Drawing, Lines};
pub use input::{Action, Event, Key, Modifiers, TextInput};
pub use knight::Origin;
pub use paint::cover;
pub use style::Style;
pub use tree::{Align, Id, Image, Press, Rect, Ui};

/// The look that comes with the engine.
pub const BASE_THEME: &str = include_str!("base.css");
