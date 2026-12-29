// SPDX-License-Identifier: MIT
//! The X Keyboard Extension: what the core protocol's table of keys can't say,
//! such as which modifiers choose what on a key, and several layouts.
//!
//! Plain GTK 3 windows crash on the first key without it. Apps can read the
//! keyboard and follow its state here. Changing it is up to the user, so
//! requests for that have no effect.
use crate::keymap::Table;
use crate::server::*;
use crate::xinput::KEYBOARD;
use bw_abi::keep;
use x11rb_protocol::protocol::xkb::*;
use x11rb_protocol::protocol::xproto::{KeyButMask, ModMask};
use x11rb_protocol::protocol::Request as R;

const FIRST: u8 = 8;
const KEYS: u8 = 248;
/// The number of the event, among those of this extension.
const STATE_NOTIFY: u8 = 2;
const LIGHTS: [(&str, u32); 2] = [("Caps Lock", CAPS_LOCK), ("Num Lock", NUM_LOCK)];
const CAPS_LOCK: u32 = 0xffe5;
const NUM_LOCK: u32 = 0xff7f;

/// Modifiers and layouts, each as what is held, on until the next key, locked,
/// and all of it together.
pub type State = ([u32; 4], [u32; 4]);

/// What a connection has said about the keyboard.
#[derive(Default)]
pub struct Reader {
    /// It knows this extension.
    pub on: bool,
    /// Held keys shall go down again and again without coming up.
    pub detectable: bool,
    /// Changes it wants to hear about.
    wants: u16,
    told: State,
}

keep!(struct Reader { on, detectable, wants, told });

/// Part of a list as a request asks for it: all, or so many from the first.
fn part<T: Clone>(list: &[T], all: bool, first: u8, count: u8) -> (u8, Vec<T>) {
    if all {
        return (0, list.to_vec());
    }
    let first = (first as usize).min(list.len());
    let end = (first + count as usize).min(list.len());
    (first as u8, list[first..end].to_vec())
}

fn real(mods: u32) -> ModMask {
    (mods as u16 & 0xff).into()
}

impl Server {
    /// What an app may know about the state. Which keys are held is not for
    /// everybody.
    fn keyboard_state(&self, c: u32) -> State {
        let mods = self.input.keymap.all_modifiers();
        let groups = self.input.keymap.layouts();
        if self.has_keyboard(c) {
            (mods, groups)
        } else {
            ([0, 0, mods[2], mods[2]], [0, 0, groups[2], groups[2]])
        }
    }

    /// The layout in use, for those who know that there can be several.
    pub fn group(&self, c: u32) -> u8 {
        let on = self.clients.get(&c).is_some_and(|c| c.keyboard.on);
        if on {
            self.input.keymap.layouts()[3].min(3) as u8
        } else {
            0
        }
    }

    /// Tell apps whose view of the modifiers and the layout has changed.
    pub fn tell_state(&mut self) {
        let readers: Vec<u32> = self.clients.iter().filter(|(_, c)| c.keyboard.wants != 0).map(|(c, _)| *c).collect();
        for c in readers {
            let state = self.keyboard_state(c);
            let time = self.time();
            let k = &mut self.clients.get_mut(&c).unwrap().keyboard;
            let old = std::mem::replace(&mut k.told, state);
            // Effective, held, latched, locked; the same for the layouts.
            let order = [3, 0, 1, 2];
            let bit = |new: u32, old: u32, n: usize| ((new != old) as u16) << n;
            let mut changed = 0;
            for (n, i) in order.into_iter().enumerate() {
                changed |= bit(state.0[i], old.0[i], n) | bit(state.1[i], old.1[i], n + 4);
            }
            if changed & 1 != 0 {
                // The rest is the same as the effective ones.
                changed |= 0x1f00;
            }
            if changed & k.wants == 0 {
                continue;
            }
            let ([base, latched, locked, all], [base_group, latched_group, locked_group, group]) = state;
            let e = StateNotifyEvent {
                response_type: XKB.event,
                xkb_type: STATE_NOTIFY,
                sequence: 0,
                time,
                device_id: KEYBOARD as u8,
                mods: real(all),
                base_mods: real(base),
                latched_mods: real(latched),
                locked_mods: real(locked),
                group: (group.min(3) as u8).into(),
                base_group: base_group as i16,
                latched_group: latched_group as i16,
                locked_group: (locked_group.min(3) as u8).into(),
                compat_state: real(all),
                grab_mods: real(all),
                compat_grab_mods: real(all),
                lookup_mods: real(all),
                compat_loockup_mods: real(all),
                ptr_btn_state: KeyButMask::default(),
                changed: changed.into(),
                keycode: 0,
                event_type: 0,
                request_major: 0,
                request_minor: 0,
            };
            self.event(c, e);
        }
    }

    fn select_state(&mut self, c: u32, r: SelectEventsRequest) {
        let state = self.keyboard_state(c);
        let k = &mut self.clients.get_mut(&c).unwrap().keyboard;
        k.told = state;
        let bit = u16::from(EventType::STATE_NOTIFY);
        if u16::from(r.clear) & bit != 0 {
            k.wants = 0;
        } else if u16::from(r.select_all) & bit != 0 {
            k.wants = 0x3fff;
        } else if let Some(s) = &r.details.state_notify {
            let (which, on) = (u16::from(s.affect_state), u16::from(s.state_details));
            k.wants = k.wants & !which | on & which;
        }
    }

    fn keyboard_map(&mut self, c: u32, r: GetMapRequest) {
        let t = self.input.keymap.table();
        let (full, some) = (u16::from(r.full), u16::from(r.partial));
        let has = |p: MapPart| (full | some) & u16::from(p) != 0;
        let all = |p: MapPart| full & u16::from(p) != 0;
        let from = |first: u8| first.saturating_sub(FIRST);

        let (first_type, types) = part(&t.types, all(MapPart::KEY_TYPES), r.first_type, r.n_types);
        let (first_sym, syms) = part(&t.keys, all(MapPart::KEY_SYMS), from(r.first_key_sym), r.n_key_syms);
        let keys: Vec<(u8, u8, u16)> = (FIRST..=255).map(|k| (k, t.modifiers[k as usize], t.named_on(k))).collect();
        let (first_mod, mods) = part(&keys, all(MapPart::MODIFIER_MAP), from(r.first_mod_map_key), r.n_mod_map_keys);
        let (first_named, named) =
            part(&keys, all(MapPart::VIRTUAL_MOD_MAP), from(r.first_v_mod_map_key), r.n_v_mod_map_keys);
        let virtual_mods = if all(MapPart::VIRTUAL_MODS) { u16::MAX } else { r.virtual_mods.into() } & t.all_named();

        let types = has(MapPart::KEY_TYPES).then_some(types);
        let syms = has(MapPart::KEY_SYMS).then_some(syms);
        let mod_count = mods.len() as u8;
        let mods: Vec<_> = mods.iter().filter(|k| k.1 != 0).map(|k| (k.0, k.1 as u16)).collect();
        let mods: Vec<_> = mods.into_iter().map(|(keycode, m)| KeyModMap { keycode, mods: m.into() }).collect();
        let named_count = named.len() as u8;
        let named: Vec<_> = named.iter().filter(|k| k.2 != 0).collect();
        let named: Vec<_> = named.iter().map(|k| KeyVModMap { keycode: k.0, vmods: k.2.into() }).collect();
        let bits = t.named.iter().enumerate().filter(|(i, _)| virtual_mods >> i & 1 != 0);
        let named_bits: Vec<ModMask> = bits.map(|(_, n)| (n.mods as u16).into()).collect();
        let (n_types, n_key_syms) = (types.as_ref().map_or(0, Vec::len) as u8, syms.as_ref().map_or(0, Vec::len) as u8);
        // What keys do besides is our business, so nothing is on any of them.
        let when = |p: MapPart, n: u8| if has(p) { n } else { 0 };
        let total_syms = syms.iter().flatten().map(|k| k.syms.len() as u16).sum();
        let map = GetMapMap {
            types_rtrn: types,
            syms_rtrn: syms,
            key_actions: has(MapPart::KEY_ACTIONS)
                .then(|| GetMapMapKeyActions { acts_rtrn_count: vec![0; KEYS as usize], acts_rtrn_acts: vec![] }),
            behaviors_rtrn: has(MapPart::KEY_BEHAVIORS).then(Vec::new),
            vmods_rtrn: has(MapPart::VIRTUAL_MODS).then_some(named_bits),
            explicit_rtrn: has(MapPart::EXPLICIT_COMPONENTS).then(Vec::new),
            modmap_rtrn: has(MapPart::MODIFIER_MAP).then_some(mods),
            vmodmap_rtrn: has(MapPart::VIRTUAL_MOD_MAP).then_some(named),
        };
        let reply = GetMapReply {
            device_id: KEYBOARD as u8,
            sequence: 0,
            length: 0,
            min_key_code: FIRST,
            max_key_code: 255,
            first_type,
            n_types,
            total_types: t.types.len() as u8,
            first_key_sym: FIRST + first_sym,
            total_syms,
            n_key_syms,
            first_key_action: FIRST,
            total_actions: 0,
            n_key_actions: when(MapPart::KEY_ACTIONS, KEYS),
            first_key_behavior: FIRST,
            n_key_behaviors: when(MapPart::KEY_BEHAVIORS, KEYS),
            total_key_behaviors: 0,
            first_key_explicit: FIRST,
            n_key_explicit: when(MapPart::EXPLICIT_COMPONENTS, KEYS),
            total_key_explicit: 0,
            first_mod_map_key: FIRST + first_mod,
            n_mod_map_keys: when(MapPart::MODIFIER_MAP, mod_count),
            total_mod_map_keys: map.modmap_rtrn.as_ref().map_or(0, Vec::len) as u8,
            first_v_mod_map_key: FIRST + first_named,
            n_v_mod_map_keys: when(MapPart::VIRTUAL_MOD_MAP, named_count),
            total_v_mod_map_keys: map.vmodmap_rtrn.as_ref().map_or(0, Vec::len) as u8,
            virtual_mods: if has(MapPart::VIRTUAL_MODS) { virtual_mods } else { 0 }.into(),
            map,
        };
        self.reply(c, reply);
    }

    fn keyboard_names(&mut self, c: u32, r: GetNamesRequest) {
        let t: Table = self.input.keymap.table().clone();
        let has = |d: NameDetail| u32::from(r.which) & u32::from(d) != 0;
        let name = self.atom("blackwind");
        let types: Vec<u32> = t.type_names.iter().map(|n| self.atom(n)).collect();
        let named: Vec<u32> = t.named.iter().map(|n| self.atom(n.name)).collect();
        let groups: Vec<u32> = t.layouts.iter().map(|n| self.atom(n)).collect();
        let lights: Vec<u32> = LIGHTS.iter().map(|l| self.atom(l.0)).collect();
        let levels: Vec<u8> = t.types.iter().map(|t| t.num_levels).collect();
        let level_count: usize = levels.iter().map(|n| *n as usize).sum();
        let one = |d| has(d).then_some(name);
        let value_list = GetNamesValueList {
            keycodes_name: one(NameDetail::KEYCODES),
            geometry_name: one(NameDetail::GEOMETRY),
            symbols_name: one(NameDetail::SYMBOLS),
            phys_symbols_name: one(NameDetail::PHYS_SYMBOLS),
            types_name: one(NameDetail::TYPES),
            compat_name: one(NameDetail::COMPAT),
            type_names: has(NameDetail::KEY_TYPE_NAMES).then_some(types),
            kt_level_names: has(NameDetail::KT_LEVEL_NAMES).then(|| GetNamesValueListKTLevelNames {
                n_levels_per_type: levels,
                kt_level_names: vec![0; level_count],
            }),
            indicator_names: has(NameDetail::INDICATOR_NAMES).then_some(lights),
            virtual_mod_names: has(NameDetail::VIRTUAL_MOD_NAMES).then_some(named),
            groups: has(NameDetail::GROUP_NAMES).then_some(groups),
            key_names: has(NameDetail::KEY_NAMES).then(|| t.key_names.iter().map(|n| KeyName { name: *n }).collect()),
            key_aliases: has(NameDetail::KEY_ALIASES).then(Vec::new),
            radio_group_names: has(NameDetail::RG_NAMES).then(Vec::new),
        };
        let reply = GetNamesReply {
            device_id: KEYBOARD as u8,
            sequence: 0,
            length: 0,
            min_key_code: FIRST,
            max_key_code: 255,
            n_types: t.types.len() as u8,
            group_names: ((1u8 << t.layouts.len()) - 1).into(),
            virtual_mods: t.all_named().into(),
            first_key: FIRST,
            n_keys: KEYS,
            indicators: (1 << LIGHTS.len()) - 1,
            n_radio_groups: 0,
            n_key_aliases: 0,
            n_kt_levels: level_count as u16,
            value_list,
        };
        self.reply(c, reply);
    }

    /// Each light: the modifier it shows, and whether it is on.
    fn lights(&self) -> [(u8, bool); LIGHTS.len()] {
        let locked = self.input.keymap.all_modifiers()[2];
        LIGHTS.map(|(_, symbol)| {
            let mods = self.input.keymap.modifiers_of(symbol);
            (mods, locked & mods as u32 != 0)
        })
    }

    pub fn keyboard(&mut self, c: u32, request: R) -> Res {
        let (sequence, length) = (0, 0);
        let device_id = KEYBOARD as u8;
        let on = self.lights().iter().enumerate().fold(0, |a, (i, l)| a | (l.1 as u32) << i);
        match request {
            R::XkbUseExtension(r) => {
                let supported = r.wanted_major == 1;
                self.clients.get_mut(&c).unwrap().keyboard.on |= supported;
                let (server_major, server_minor) = (1, 0);
                self.reply(c, UseExtensionReply { supported, sequence, length, server_major, server_minor });
            }
            R::XkbSelectEvents(r) => self.select_state(c, r),
            R::XkbGetState(_) => {
                let state = self.keyboard_state(c);
                let ([base, latched, locked, all], [base_group, latched_group, locked_group, group]) = state;
                let buttons = self.input.buttons & 0x1f00;
                let reply = GetStateReply {
                    device_id,
                    sequence,
                    length,
                    mods: real(all),
                    base_mods: real(base),
                    latched_mods: real(latched),
                    locked_mods: real(locked),
                    group: (group.min(3) as u8).into(),
                    locked_group: (locked_group.min(3) as u8).into(),
                    base_group: base_group as i16,
                    latched_group: latched_group as i16,
                    compat_state: real(all),
                    grab_mods: real(all),
                    compat_grab_mods: real(all),
                    lookup_mods: real(all),
                    compat_lookup_mods: real(all),
                    ptr_btn_state: buttons.into(),
                };
                self.reply(c, reply);
            }
            R::XkbGetMap(r) => self.keyboard_map(c, r),
            R::XkbGetNames(r) => self.keyboard_names(c, r),
            R::XkbPerClientFlags(r) => {
                let known = u32::from(PerClientFlag::DETECTABLE_AUTO_REPEAT);
                let k = &mut self.clients.get_mut(&c).unwrap().keyboard;
                if u32::from(r.change) & known != 0 {
                    k.detectable = u32::from(r.value) & known != 0;
                }
                let value = if k.detectable { known } else { 0 };
                let reply = PerClientFlagsReply {
                    device_id,
                    sequence,
                    length,
                    supported: known.into(),
                    value: value.into(),
                    auto_ctrls: 0u32.into(),
                    auto_ctrls_values: 0u32.into(),
                };
                self.reply(c, reply);
            }
            R::XkbGetControls(_) => {
                let keymap = &self.input.keymap;
                let mut per_key_repeat = [0; 32];
                (FIRST..=255)
                    .filter(|k| keymap.repeats(*k))
                    .for_each(|k| per_key_repeat[k as usize / 8] |= 1 << (k % 8));
                let reply = GetControlsReply {
                    device_id,
                    num_groups: keymap.table().layouts.len() as u8,
                    repeat_delay: crate::input::REPEAT_DELAY.as_millis() as u16,
                    repeat_interval: crate::input::REPEAT_EVERY.as_millis() as u16,
                    enabled_controls: BoolCtrl::REPEAT_KEYS,
                    per_key_repeat,
                    ..Default::default()
                };
                self.reply(c, reply);
            }
            R::XkbGetCompatMap(_) => {
                // Xlib fails if there is nothing at all. This does nothing.
                let action = SIAction { type_: SAType::NO_ACTION, data: [0; 7] };
                let nothing =
                    SymInterpret { sym: 0, mods: 0u16.into(), match_: 0, virtual_mod: 0u8.into(), flags: 0, action };
                let si_rtrn = vec![nothing];
                self.reply(c, GetCompatMapReply { device_id, n_total_si: 1, si_rtrn, ..Default::default() });
            }
            R::XkbGetIndicatorState(_) => {
                self.reply(c, GetIndicatorStateReply { device_id, sequence, length, state: on });
            }
            R::XkbGetIndicatorMap(r) => {
                let known = (1 << LIGHTS.len()) - 1;
                let which = r.which & known;
                let lights = self.lights();
                let maps = lights.iter().enumerate().filter(|(i, _)| which >> i & 1 != 0).map(|(_, (mods, _))| {
                    let mods = real(*mods as u32);
                    let which_mods = IMModsWhich::USE_LOCKED;
                    IndicatorMap { which_mods, mods, real_mods: mods, ..Default::default() }
                });
                let maps: Vec<_> = maps.collect();
                let n_indicators = maps.len() as u8;
                let reply = GetIndicatorMapReply {
                    device_id,
                    sequence,
                    length,
                    which,
                    real_indicators: known,
                    n_indicators,
                    maps,
                };
                self.reply(c, reply);
            }
            R::XkbGetNamedIndicator(r) => {
                self.check_atom(r.indicator)?;
                let i = LIGHTS.iter().position(|l| l.0.as_bytes() == self.atom_name(r.indicator));
                let (mods, on) = i.map_or((0, false), |i| self.lights()[i]);
                let reply = GetNamedIndicatorReply {
                    device_id,
                    indicator: r.indicator,
                    found: i.is_some(),
                    on,
                    real_indicator: i.is_some(),
                    ndx: i.unwrap_or(0) as u8,
                    map_which_mods: IMModsWhich::USE_LOCKED,
                    map_mods: real(mods as u32),
                    map_real_mods: real(mods as u32),
                    supported: true,
                    ..Default::default()
                };
                self.reply(c, reply);
            }
            R::XkbGetDeviceInfo(r) => {
                let reply = GetDeviceInfoReply {
                    device_id,
                    sequence,
                    length,
                    present: 0u16.into(),
                    supported: 0u16.into(),
                    unsupported: r.wanted,
                    first_btn_wanted: 0,
                    n_btns_wanted: 0,
                    first_btn_rtrn: 0,
                    total_btns: 0,
                    has_own_state: true,
                    dflt_kbd_fb: 0,
                    dflt_led_fb: 0,
                    dev_type: self.atom("KEYBOARD"),
                    name: b"BlackWind keyboard".to_vec(),
                    btn_actions: vec![],
                    leds: vec![],
                };
                self.reply(c, reply);
            }
            R::XkbListComponents(_) => self.reply(c, ListComponentsReply { device_id, ..Default::default() }),
            R::XkbGetKbdByName(_) => {
                let replies = GetKbdByNameReplies {
                    types: None,
                    compat_map: None,
                    indicator_maps: None,
                    key_names: None,
                    geometry: None,
                };
                let reply = GetKbdByNameReply {
                    device_id,
                    sequence,
                    length,
                    min_key_code: FIRST,
                    max_key_code: 255,
                    loaded: false,
                    new_keyboard: false,
                    found: 0u16.into(),
                    reported: 0u16.into(),
                    replies,
                };
                self.reply(c, reply);
            }
            R::XkbSetDebuggingFlags(_) => self.reply(c, SetDebuggingFlagsReply::default()),
            R::XkbBell(_)
            | R::XkbLatchLockState(_)
            | R::XkbSetControls(_)
            | R::XkbSetMap(_)
            | R::XkbSetCompatMap(_)
            | R::XkbSetIndicatorMap(_)
            | R::XkbSetNamedIndicator(_)
            | R::XkbSetNames(_)
            | R::XkbSetDeviceInfo(_) => {}
            other => return self.damage_request(c, other),
        }
        Ok(())
    }
}
