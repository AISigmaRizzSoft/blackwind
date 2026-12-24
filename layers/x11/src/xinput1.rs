// SPDX-License-Identifier: MIT
//! Version 1 of the X Input Extension. Apps that support drawing tablets often
//! still use it, to look for one.
//!
//! We have none, so all that these requests get is a correct answer. In
//! particular no app gets the events of version 1: mouse and keyboard come by
//! the core protocol and version 2.
use crate::server::*;
use crate::xinput::{KEYBOARD, KEYBOARD_SOURCE, POINTER, POINTER_SOURCE};
use x11rb_protocol::protocol::xinput::*;
use x11rb_protocol::protocol::xproto::{GrabStatus, InputFocus, MappingStatus, SetInputFocusRequest};
use x11rb_protocol::protocol::Request as R;

const BAD_DEVICE: u8 = XINPUT.error;
const BAD_CLASS: u8 = XINPUT.error + 4;
/// Where events of each class begin.
const KEYS: u8 = XINPUT.event + 1;
const BUTTONS: u8 = XINPUT.event + 3;
const FOCUS: u8 = XINPUT.event + 6;
const STATE: u8 = XINPUT.event + 10;

/// Whether a device has keys. The other ones have buttons.
fn check(device: u8) -> Res<bool> {
    match device as u16 {
        POINTER | POINTER_SOURCE => Ok(false),
        KEYBOARD | KEYBOARD_SOURCE => Ok(true),
        _ => Err(Fail(BAD_DEVICE, device as u32)),
    }
}

/// The same for a device that must have keys.
fn check_keys(device: u8) -> Res {
    check(device)?.then_some(()).ok_or(Fail(BAD_MATCH, device as u32))
}

fn check_buttons(device: u8) -> Res {
    (!check(device)?).then_some(()).ok_or(Fail(BAD_MATCH, device as u32))
}

fn check_classes(classes: &[u32]) -> Res {
    // The device is in the second byte.
    let bad = classes.iter().find(|c| check((*c >> 8) as u8).is_err());
    bad.map_or(Ok(()), |c| Err(Fail(BAD_CLASS, *c)))
}

impl Server {
    pub fn xinput1(&mut self, c: u32, request: R) -> Res {
        let (sequence, length) = (0, 0);
        match request {
            R::XinputOpenDevice(r) => {
                let mut all = match check(r.device_id)? {
                    // Masters belong to version 2.
                    _ if r.device_id as u16 <= KEYBOARD => return Err(Fail(BAD_DEVICE, r.device_id as u32)),
                    true => vec![(InputClass::KEY, KEYS), (InputClass::FOCUS, FOCUS)],
                    false => vec![(InputClass::BUTTON, BUTTONS)],
                };
                all.push((InputClass::OTHER, STATE));
                let info = |(class_id, event_type_base)| InputClassInfo { class_id, event_type_base };
                let class_info = all.into_iter().map(info).collect();
                let xi_reply_type = OPEN_DEVICE_REQUEST;
                self.reply(c, OpenDeviceReply { xi_reply_type, sequence, length, class_info });
            }
            R::XinputCloseDevice(r) => drop(check(r.device_id)?),
            R::XinputSelectExtensionEvent(r) => {
                self.window(r.window)?;
                check_classes(&r.classes)?;
            }
            R::XinputGetSelectedExtensionEvents(r) => {
                self.window(r.window)?;
                let xi_reply_type = GET_SELECTED_EXTENSION_EVENTS_REQUEST;
                self.reply(c, GetSelectedExtensionEventsReply { xi_reply_type, ..Default::default() });
            }
            R::XinputChangeDeviceDontPropagateList(r) => {
                self.window(r.window)?;
                check_classes(&r.classes)?;
            }
            R::XinputGetDeviceDontPropagateList(r) => {
                self.window(r.window)?;
                let xi_reply_type = GET_DEVICE_DONT_PROPAGATE_LIST_REQUEST;
                self.reply(c, GetDeviceDontPropagateListReply { xi_reply_type, ..Default::default() });
            }
            // Only the core protocol can have the devices for itself.
            R::XinputGrabDevice(r) => {
                self.window(r.grab_window)?;
                check(r.device_id)?;
                let (xi_reply_type, status) = (GRAB_DEVICE_REQUEST, GrabStatus::ALREADY_GRABBED);
                self.reply(c, GrabDeviceReply { xi_reply_type, sequence, length, status });
            }
            R::XinputUngrabDevice(r) => drop(check(r.device_id)?),
            R::XinputAllowDeviceEvents(r) => drop(check(r.device_id)?),
            R::XinputGrabDeviceKey(r) => {
                self.window(r.grab_window)?;
                check_keys(r.grabbed_device)?;
            }
            R::XinputUngrabDeviceKey(r) => {
                self.window(r.grab_window)?;
                check_keys(r.grabbed_device)?;
            }
            R::XinputGrabDeviceButton(r) => {
                self.window(r.grab_window)?;
                check_buttons(r.grabbed_device)?;
            }
            R::XinputUngrabDeviceButton(r) => {
                self.window(r.grab_window)?;
                check_buttons(r.grabbed_device)?;
            }
            R::XinputSendExtensionEvent(r) => drop(check(r.device_id)?),
            R::XinputGetDeviceFocus(r) => {
                if !check(r.device_id)? {
                    return Err(Fail(BAD_DEVICE, r.device_id as u32));
                }
                let (xi_reply_type, time) = (GET_DEVICE_FOCUS_REQUEST, self.time());
                let (focus, revert_to) = (self.input.focus.0, InputFocus::PARENT);
                self.reply(c, GetDeviceFocusReply { xi_reply_type, sequence, length, focus, time, revert_to });
            }
            R::XinputSetDeviceFocus(r) => {
                check_keys(r.device_id)?;
                let r = SetInputFocusRequest { revert_to: r.revert_to, focus: r.focus, time: r.time };
                return self.set_input_focus(c, r);
            }
            // The same as in the core protocol.
            R::XinputGetDeviceKeyMapping(r) => {
                check_keys(r.device_id)?;
                let (keysyms_per_keycode, keysyms) = self.symbols(c, r.first_keycode, r.count)?;
                let xi_reply_type = GET_DEVICE_KEY_MAPPING_REQUEST;
                self.reply(c, GetDeviceKeyMappingReply { xi_reply_type, sequence, keysyms_per_keycode, keysyms });
            }
            R::XinputGetDeviceModifierMapping(r) => {
                check_keys(r.device_id)?;
                let (xi_reply_type, keymaps) =
                    (GET_DEVICE_MODIFIER_MAPPING_REQUEST, self.input.keymap.modifiers.concat());
                self.reply(c, GetDeviceModifierMappingReply { xi_reply_type, sequence, length, keymaps });
            }
            R::XinputGetDeviceButtonMapping(r) => {
                check_buttons(r.device_id)?;
                let (xi_reply_type, map) = (GET_DEVICE_BUTTON_MAPPING_REQUEST, (1..=9).collect());
                self.reply(c, GetDeviceButtonMappingReply { xi_reply_type, sequence, length, map });
            }
            R::XinputQueryDeviceState(r) => {
                let (len, data) = if check(r.device_id)? {
                    (36, InputStateData::Key(InputStateDataKey { num_keys: 248, keys: self.keys_for(c) }))
                } else {
                    let mut buttons = [0; 32];
                    buttons[0] = (self.input.buttons >> 8 << 1) as u8;
                    (36, InputStateData::Button(InputStateDataButton { num_buttons: 9, buttons }))
                };
                let (xi_reply_type, classes) = (QUERY_DEVICE_STATE_REQUEST, vec![InputState { len, data }]);
                self.reply(c, QueryDeviceStateReply { xi_reply_type, sequence, length, classes });
            }
            R::XinputGetFeedbackControl(r) => {
                check(r.device_id)?;
                let (xi_reply_type, feedbacks) = (GET_FEEDBACK_CONTROL_REQUEST, vec![]);
                self.reply(c, GetFeedbackControlReply { xi_reply_type, sequence, length, feedbacks });
            }
            R::XinputListDeviceProperties(r) => {
                check(r.device_id)?;
                let (xi_reply_type, atoms) = (LIST_DEVICE_PROPERTIES_REQUEST, vec![]);
                self.reply(c, ListDevicePropertiesReply { xi_reply_type, sequence, length, atoms });
            }
            R::XinputGetDeviceProperty(r) => {
                check(r.device_id)?;
                // There are none.
                let mut none = vec![0; 32];
                (none[0], none[1], none[20]) = (1, GET_DEVICE_PROPERTY_REQUEST, r.device_id);
                self.reply_bytes(c, none);
            }
            // The user decides about these. An app is told that somebody else is
            // using the device, which is a possible answer.
            R::XinputSetDeviceModifierMapping(r) => {
                check_keys(r.device_id)?;
                let (xi_reply_type, status) = (SET_DEVICE_MODIFIER_MAPPING_REQUEST, MappingStatus::BUSY);
                self.reply(c, SetDeviceModifierMappingReply { xi_reply_type, sequence, length, status });
            }
            R::XinputSetDeviceButtonMapping(r) => {
                check_buttons(r.device_id)?;
                let (xi_reply_type, status) = (SET_DEVICE_BUTTON_MAPPING_REQUEST, MappingStatus::BUSY);
                self.reply(c, SetDeviceButtonMappingReply { xi_reply_type, sequence, length, status });
            }
            R::XinputChangeDeviceKeyMapping(r) => check_keys(r.device_id)?,
            R::XinputChangeFeedbackControl(r) => drop(check(r.device_id)?),
            R::XinputDeviceBell(r) => drop(check(r.device_id)?),
            R::XinputChangeDeviceProperty(r) => {
                check(r.device_id)?;
                return Err(Fail(BAD_ACCESS, r.device_id as u32));
            }
            R::XinputDeleteDeviceProperty(r) => {
                check(r.device_id)?;
                return Err(Fail(BAD_ACCESS, r.device_id as u32));
            }
            // No device has axes in version 1.
            R::XinputSetDeviceMode(SetDeviceModeRequest { device_id, .. })
            | R::XinputSetDeviceValuators(SetDeviceValuatorsRequest { device_id, .. })
            | R::XinputGetDeviceMotionEvents(GetDeviceMotionEventsRequest { device_id, .. })
            | R::XinputGetDeviceControl(GetDeviceControlRequest { device_id, .. })
            | R::XinputChangeDeviceControl(ChangeDeviceControlRequest { device_id, .. }) => {
                check(device_id)?;
                return Err(Fail(BAD_MATCH, device_id as u32));
            }
            // No other could become the main one, as X.org says too.
            R::XinputChangeKeyboardDevice(r) => return Err(Fail(BAD_DEVICE, r.device_id as u32)),
            R::XinputChangePointerDevice(r) => return Err(Fail(BAD_DEVICE, r.device_id as u32)),
            other => return self.keyboard(c, other),
        }
        Ok(())
    }
}
