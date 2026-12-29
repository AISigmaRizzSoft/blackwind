// SPDX-License-Identifier: MIT
//! `libbw_app.so`: programs with libknight windows, and what their users chose. The interface crate explains it.
#![recursion_limit = "512"]
mod kana;
mod keyboard;
mod panels;
mod pictures;
mod session;
mod settings;
mod sound;
mod symbols;
mod themes;
mod titlebar;
mod widgets;

use bw_abi::Outcome;
use interface::abi::{Functions, NewBar, SessionFunctions};
use interface::keyboard::KeyboardFunctions;
use interface::settings::SettingsFunctions;
use interface::themes::ThemeFunctions;
use interface::titlebar::{Button, TitleBarFunctions};
use interface::widgets::WidgetFunctions;
use keyboard::Keyboard;
use knight::Fonts;
use session::Session;
use stabby::{string::String as SString, vec::Vec as SVec};
use titlebar::{Look, TitleBar};

bw_abi::export!(
    Functions,
    Functions {
        new_session,
        drop_session,
        new_keyboard,
        keyboard_from_text,
        drop_keyboard,
        new_look,
        drop_look,
        new_title_bar,
        drop_title_bar,
        session: interface::session_functions!([bw_abi::serve] Session),
        keyboard: interface::keyboard_functions!([bw_abi::serve] Keyboard),
        title_bar: interface::title_bar_functions!([bw_abi::serve] TitleBar),
        settings: interface::settings_functions!([bw_abi::serve_functions] settings),
        widgets: interface::widget_functions!([bw_abi::serve_functions] widgets),
        themes: interface::theme_functions!([bw_abi::serve_functions] themes),
    }
);

// The interface crate only passes on pointers that it got from here, and none after it gave them back.

fn boxed<T>(v: T) -> *mut () {
    Box::into_raw(Box::new(v)).cast()
}

extern "C" fn new_session(css: SString) -> Outcome<*mut ()> {
    Session::new(&css).map(boxed).into()
}

extern "C" fn drop_session(raw: *mut ()) {
    drop(unsafe { Box::<Session>::from_raw(raw.cast()) })
}

extern "C" fn new_keyboard() -> Outcome<*mut ()> {
    Keyboard::new().map(boxed).into()
}

extern "C" fn keyboard_from_text(layout: SString) -> Outcome<*mut ()> {
    Keyboard::from_text(layout.to_string()).map(boxed).into()
}

extern "C" fn drop_keyboard(raw: *mut ()) {
    drop(unsafe { Box::<Keyboard>::from_raw(raw.cast()) })
}

extern "C" fn new_look(fonts: *mut ()) -> *mut () {
    boxed(Look::new(unsafe { Fonts::from_raw(fonts) }))
}

extern "C" fn drop_look(raw: *mut ()) {
    drop(unsafe { Box::<Look>::from_raw(raw.cast()) })
}

extern "C" fn new_title_bar(look: *mut (), title: SString, buttons: SVec<Button>, height: i32) -> NewBar {
    let look = unsafe { &*look.cast::<Look>() };
    let bar = TitleBar::new(look, &title, &buttons, (height > 0).then_some(height));
    NewBar { height: bar.height, raw: boxed(bar) }
}

extern "C" fn drop_title_bar(raw: *mut ()) {
    drop(unsafe { Box::<TitleBar>::from_raw(raw.cast()) })
}
