// SPDX-License-Identifier: MIT
//! State that a program hands over to its next version. See [`bwos::successor`].
//!
//! Things that implement [`Keep`] turn into a [`State`] and back. Everything in there has a name, so versions don't
//! have to agree on it entirely: what one doesn't know is ignored, and [`keep!`](crate::keep!) can say what something is
//! if an older version didn't write it.
use bwos::successor::{self, Inherited};
use bwos::{Access, Channel, Handle, SharedMemory};
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Also for true, false and nothing
    Number(i64),
    Bytes(Vec<u8>),
    List(Vec<State>),
    Map(BTreeMap<String, State>),
    /// Where there are bytes or pixels in [`Out::large`]: the first word, and how many bytes or pixels
    Large(u64, u64),
}

/// Lists with more words than this are written there.
const LARGE: usize = 1000;

/// The state was written by us, so this is only against mistakes.
const MAX_DEPTH: usize = 1000;

impl State {
    fn write(&self, out: &mut Vec<u8>) {
        let bytes = |out: &mut Vec<u8>, b: &[u8]| {
            out.extend((b.len() as u64).to_le_bytes());
            out.extend(b);
        };
        match self {
            State::Number(n) => {
                out.push(0);
                out.extend(n.to_le_bytes());
            }
            State::Bytes(b) => {
                out.push(1);
                bytes(out, b);
            }
            State::List(l) => {
                out.push(2);
                out.extend((l.len() as u64).to_le_bytes());
                l.iter().for_each(|s| s.write(out));
            }
            State::Map(m) => {
                out.push(3);
                out.extend((m.len() as u64).to_le_bytes());
                for (k, s) in m {
                    bytes(out, k.as_bytes());
                    s.write(out);
                }
            }
            State::Large(start, count) => {
                out.push(4);
                out.extend(start.to_le_bytes());
                out.extend(count.to_le_bytes());
            }
        }
    }

    fn read(rest: &mut &[u8], depth: usize) -> Option<State> {
        fn number(rest: &mut &[u8]) -> Option<u64> {
            let (n, r) = rest.split_first_chunk()?;
            *rest = r;
            Some(u64::from_le_bytes(*n))
        }
        fn bytes(rest: &mut &[u8]) -> Option<Vec<u8>> {
            let n = number(rest)? as usize;
            let (b, r) = rest.split_at_checked(n)?;
            *rest = r;
            Some(b.into())
        }
        let (kind, r) = rest.split_first().filter(|_| depth < MAX_DEPTH)?;
        *rest = r;
        Some(match kind {
            0 => State::Number(number(rest)? as i64),
            1 => State::Bytes(bytes(rest)?),
            2 => State::List((0..number(rest)?).map(|_| State::read(rest, depth + 1)).collect::<Option<_>>()?),
            3 => {
                let one =
                    |rest: &mut &[u8]| Some((String::from_utf8(bytes(rest)?).ok()?, State::read(rest, depth + 1)?));
                State::Map((0..number(rest)?).map(|_| one(rest)).collect::<Option<_>>()?)
            }
            4 => State::Large(number(rest)?, number(rest)?),
            _ => return None,
        })
    }

    pub fn get(&self, name: &str) -> Option<&State> {
        match self {
            State::Map(m) => m.get(name),
            _ => None,
        }
    }

    pub fn number(&self) -> Result<i64, String> {
        match self {
            State::Number(n) => Ok(*n),
            _ => Err("not a number".into()),
        }
    }

    pub fn bytes(&self) -> Result<&[u8], String> {
        match self {
            State::Bytes(b) => Ok(b),
            _ => Err("not bytes".into()),
        }
    }

    pub fn list(&self) -> Result<&[State], String> {
        match self {
            State::List(l) => Ok(l),
            _ => Err("not a list".into()),
        }
    }
}

/// While state is written down.
#[derive(Default)]
pub struct Out {
    handles: BTreeSet<i64>,
    /// Handles that nothing else keeps open
    own: Vec<Handle>,
    /// What several things have together, by address
    shared: Vec<State>,
    known: BTreeMap<usize, usize>,
    /// Words that go straight into the memory between both versions. Libraries have none.
    large: Option<Vec<u32>>,
}

impl Out {
    /// This handle will still be there afterwards. It has to stay open until then.
    pub fn handle(&mut self, number: i64) -> State {
        self.handles.insert(number);
        State::Number(number)
    }

    /// The same for one that was made for this.
    pub fn give(&mut self, handle: Handle) -> State {
        let state = self.handle(handle.number());
        self.own.push(handle);
        state
    }
}

/// While state is read.
pub struct In {
    handles: Inherited,
    shared: Vec<State>,
    made: BTreeMap<usize, Rc<dyn Any>>,
    large: Option<successor::Large>,
}

impl In {
    fn large(&self, start: u64, words: usize, for_trial: bool) -> Result<Vec<u32>, String> {
        let words = self.large.as_ref().and_then(|l| l.read(start as usize, words, for_trial));
        words.ok_or("it goes on where there is nothing".into())
    }

    pub fn handle(&mut self, state: &State) -> Result<Handle, String> {
        let number = state.number()?;
        self.handles.take(number).ok_or(format!("there is no handle {number}"))
    }
}

/// Something that can be handed over.
pub trait Keep: Sized {
    fn write(&self, out: &mut Out) -> State;
    /// If it doesn't work, that says why.
    fn read(state: &State, from: &mut In) -> Result<Self, String>;

    /// Many of them. Bytes and pixels have a shorter way.
    #[doc(hidden)]
    fn write_all(parts: &[&[Self]], out: &mut Out) -> State {
        State::List(parts.iter().flat_map(|p| p.iter()).map(|v| v.write(out)).collect())
    }
    #[doc(hidden)]
    fn read_all(state: &State, from: &mut In) -> Result<Vec<Self>, String> {
        state.list()?.iter().map(|s| Self::read(s, from)).collect()
    }
}

/// Something inside of a shared library, for the program that hands it over with everything else. The library makes it
/// with [`Kept::new`], and its next version uses [`Kept::open`].
#[stabby::stabby]
pub struct Kept {
    state: stabby::vec::Vec<u8>,
    /// They stay open until the next version has them.
    handles: stabby::vec::Vec<i64>,
}

impl Kept {
    pub fn new(thing: &impl Keep) -> Kept {
        let mut out = Out::default();
        let state = thing.write(&mut out);
        assert!(out.own.is_empty(), "a library can't make handles for this");
        let mut bytes = vec![];
        State::List(vec![State::List(out.shared), state]).write(&mut bytes);
        Kept { state: bytes.as_slice().into(), handles: out.handles.into_iter().collect() }
    }

    pub fn open<T: Keep>(self) -> std::io::Result<T> {
        let read = || {
            let state = State::read(&mut &self.state[..], 0).ok_or("the state is damaged")?;
            let [State::List(shared), state] = state.list()? else { return Err("the state is incomplete".into()) };
            // SAFETY: they are ours since [`Kept::read`], or since the other version of the library.
            let handles = unsafe { Inherited::new(self.handles.iter().copied()) }.map_err(|e| e.to_string())?;
            T::read(state, &mut In { handles, shared: shared.clone(), made: BTreeMap::new(), large: None })
        };
        read().map_err(std::io::Error::other)
    }
}

impl Keep for Kept {
    fn write(&self, out: &mut Out) -> State {
        let handles = self.handles.iter().map(|n| out.handle(*n)).collect();
        State::List(vec![State::Bytes(self.state.to_vec()), State::List(handles)])
    }
    fn read(state: &State, from: &mut In) -> Result<Self, String> {
        let [state, handles] = state.list()? else { return Err("not what a library has kept".into()) };
        let handles = handles.list()?.iter().map(|h| from.handle(h).map(Handle::into_number));
        Ok(Kept { state: state.bytes()?.into(), handles: handles.collect::<Result<_, _>>()? })
    }
}

/// Become this program, which gets the state with [`take_over`]. Returns why not, if that isn't possible.
pub fn hand_over(program: &Path, state: &impl Keep) -> std::io::Error {
    let mut out = Out { large: Some(vec![]), ..Out::default() };
    let state = state.write(&mut out);
    let handles = State::List(out.handles.iter().map(|n| State::Number(*n)).collect());
    let mut bytes = vec![];
    State::List(vec![handles, State::List(out.shared), state]).write(&mut bytes);
    successor::become_next(
        program,
        &bytes,
        &out.large.unwrap_or_default(),
        &out.handles.iter().copied().collect::<Vec<_>>(),
    )
}

/// What the version before this one has left, if it was one. Call it first of all. Until this returns, nothing outside of
/// this program may change: if it's only a trial, it never does.
pub fn take_over<T: Keep>() -> Option<T> {
    let legacy = successor::legacy()?;
    let large = Some(legacy.large);
    let read = || {
        let state = State::read(&mut &legacy.state[..], 0).ok_or("the state is damaged")?;
        let [State::List(handles), State::List(shared), state] = state.list()? else {
            return Err("the state is incomplete".into());
        };
        let numbers = handles.iter().map(State::number).collect::<Result<Vec<_>, _>>()?;
        // SAFETY: `hand_over` has written them, and there is only one state.
        let handles = unsafe { Inherited::new(numbers) }.map_err(|e| e.to_string())?;
        T::read(state, &mut In { handles, shared: shared.clone(), made: BTreeMap::new(), large })
    };
    match read() {
        Ok(state) if legacy.is_trial => {
            // It isn't ours, so don't tidy it up.
            std::mem::forget(state);
            successor::end_trial(Ok(()))
        }
        Err(e) if legacy.is_trial => successor::end_trial(Err(e)),
        Ok(state) => Some(state),
        Err(e) => {
            // It worked in the trial.
            eprintln!("can't take over: {e}");
            std::process::exit(1)
        }
    }
}

/// Implement [`Keep`] for a struct or an enum by its fields. For a struct:
///
/// ```ignore
/// keep!(struct Window { place, title, color = Color::Red } new { drawn: false });
/// ```
///
/// Here `color` is red if an older version didn't write it, and `drawn` is never written. A type of somebody else can be
/// written as another one that it converts to and from, with `kind as u32`, or by the functions `write` and `read` of a
/// module, with `kind with module`. The latter works for enums too.
#[macro_export]
macro_rules! keep {
    (struct $name:ty { $($field:ident $(with $how:ident)? $(as $as:ty)? $(= $else:expr)?),* $(,)? } $(new { $($new:ident: $is:expr),* $(,)? })?) => {
        impl $crate::Keep for $name {
            fn write(&self, out: &mut $crate::Out) -> $crate::State {
                #[allow(clippy::unneeded_field_pattern)]
                let Self { $($field,)* $($($new: _,)*)? } = self;
                $crate::State::Map([$((stringify!($field).to_string(), $crate::keep!(@write $field, out $(, $as)? $(, with $how)?)),)*].into())
            }
            fn read(state: &$crate::State, from: &mut $crate::In) -> ::std::result::Result<Self, String> {
                Ok(Self {
                    $($field: match state.get(stringify!($field)) {
                        $(None => $else,)?
                        s => $crate::keep!(@read s, stringify!($field), from $(, $as)? $(, with $how)?),
                    },)*
                    $($($new: $is,)*)?
                })
            }
        }
    };
    (@write $field:ident, $out:ident) => { $crate::Keep::write($field, $out) };
    (@write $field:ident, $out:ident, with $how:ident) => { $how::write($field, $out) };
    (@write $field:ident, $out:ident, $as:ty) => { $crate::Keep::write(&<$as>::from(*$field), $out) };
    (@read $state:expr, $name:expr, $from:ident) => { $crate::field($state, $name, $from)? };
    (@read $state:expr, $name:expr, $from:ident, with $how:ident) => {
        $crate::part($state, $name).and_then(|s| $how::read(s, $from)).map_err(|e| format!("{}: {e}", $name))?
    };
    (@read $state:expr, $name:expr, $from:ident, $as:ty) => {
        $crate::field::<$as>($state, $name, $from)?.into()
    };
    (enum $name:ty {
        $($variant:ident $({ $($field:ident $(with $how:ident)?),* })? $(( $($part:ident $(with $by:ident)?),* ))?),* $(,)?
    }) => {
        impl $crate::Keep for $name {
            fn write(&self, #[allow(unused)] out: &mut $crate::Out) -> $crate::State {
                match self {
                    $(Self::$variant $({ $($field),* })? $(( $($part),* ))? => $crate::State::Map([
                        ("is".to_string(), $crate::State::Bytes(stringify!($variant).into())),
                        $($((stringify!($field).to_string(), $crate::keep!(@write $field, out $(, with $how)?)),)*)?
                        $($((stringify!($part).to_string(), $crate::keep!(@write $part, out $(, with $by)?)),)*)?
                    ].into()),)*
                }
            }
            fn read(state: &$crate::State, #[allow(unused)] from: &mut $crate::In) -> ::std::result::Result<Self, String> {
                let is: String = $crate::field(state.get("is"), "is", from)?;
                match is.as_str() {
                    $(stringify!($variant) => {
                        $($(let $field =
                            $crate::keep!(@read state.get(stringify!($field)), stringify!($field), from $(, with $how)?);)*)?
                        $($(let $part =
                            $crate::keep!(@read state.get(stringify!($part)), stringify!($part), from $(, with $by)?);)*)?
                        Ok(Self::$variant $({ $($field),* })? $(( $($part),* ))?)
                    })*
                    _ => Err(format!("{} can't be {is}", stringify!($name))),
                }
            }
        }
    };
}

#[doc(hidden)]
pub fn field<T: Keep>(state: Option<&State>, name: &str, from: &mut In) -> Result<T, String> {
    T::read(part(state, name)?, from).map_err(|e| format!("{name}: {e}"))
}

#[doc(hidden)]
pub fn part<'a>(state: Option<&'a State>, name: &str) -> Result<&'a State, String> {
    state.ok_or_else(|| format!("{name} is missing"))
}

macro_rules! numbers {
    ($($t:ty)*) => { numbers!(@ {} $($t)*); };
    (@ $more:tt $($t:ty)*) => { $(numbers!(@@ $more $t);)* };
    (@@ {$($more:tt)*} $t:ty) => {
        impl Keep for $t {
            fn write(&self, _: &mut Out) -> State {
                State::Number(*self as i64)
            }
            fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
                let n = state.number()?;
                // Through the sign, as large ones were written that way.
                if (n as $t) as i64 == n { Ok(n as $t) } else { Err(format!("{n} is out of range")) }
            }
            $($more)*
        }
    };
}
numbers!(u16 u64 usize i8 i16 i32 i64 isize);
numbers!(@ {
    fn write_all(parts: &[&[u8]], out: &mut Out) -> State {
        let count: usize = parts.iter().map(|p| p.len()).sum();
        match &mut out.large {
            Some(large) if count > LARGE * 4 => {
                let start = large.len();
                let bytes = parts.concat();
                let (words, rest) = bytes.as_chunks();
                large.extend(words.iter().map(|w| u32::from_le_bytes(*w)));
                let mut last = [0; 4];
                last[..rest.len()].copy_from_slice(rest);
                large.push(u32::from_le_bytes(last));
                State::Large(start as u64, count as u64)
            }
            _ => State::Bytes(parts.concat()),
        }
    }
    fn read_all(state: &State, from: &mut In) -> Result<Vec<u8>, String> {
        match state {
            State::Bytes(b) => Ok(b.clone()),
            State::Large(start, count) => {
                let count = *count as usize;
                let mut bytes: Vec<u8> =
                    from.large(*start, count.div_ceil(4), true)?.iter().flat_map(|w| w.to_le_bytes()).collect();
                bytes.truncate(count);
                Ok(bytes)
            }
            // From older versions
            _ => state.list()?.iter().map(|s| u8::read(s, from)).collect(),
        }
    }
} u8);
numbers!(@ {
    fn write_all(parts: &[&[u32]], out: &mut Out) -> State {
        let count: usize = parts.iter().map(|p| p.len()).sum();
        match &mut out.large {
            Some(large) if count > LARGE => {
                let start = large.len();
                parts.iter().for_each(|p| large.extend_from_slice(p));
                State::Large(start as u64, count as u64)
            }
            _ => State::Bytes(parts.iter().flat_map(|p| p.iter()).flat_map(|n| n.to_le_bytes()).collect()),
        }
    }
    fn read_all(state: &State, from: &mut In) -> Result<Vec<u32>, String> {
        match state {
            State::Bytes(b) => match b.as_chunks() {
                (all, []) => Ok(all.iter().map(|b| u32::from_le_bytes(*b)).collect()),
                _ => Err("a number is cut off".into()),
            },
            State::Large(start, count) => from.large(*start, *count as usize, false),
            _ => state.list()?.iter().map(|s| u32::read(s, from)).collect(),
        }
    }
} u32);

impl Keep for bool {
    fn write(&self, _: &mut Out) -> State {
        State::Number(*self as i64)
    }
    fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        Ok(state.number()? != 0)
    }
}

impl Keep for () {
    fn write(&self, _: &mut Out) -> State {
        State::Number(0)
    }
    fn read(_: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        Ok(())
    }
}

impl Keep for f64 {
    fn write(&self, _: &mut Out) -> State {
        State::Number(self.to_bits() as i64)
    }
    fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        Ok(f64::from_bits(state.number()? as u64))
    }
}

impl Keep for f32 {
    fn write(&self, out: &mut Out) -> State {
        (*self as f64).write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        Ok(f64::read(state, from)? as f32)
    }
}

impl Keep for String {
    fn write(&self, _: &mut Out) -> State {
        State::Bytes(self.as_bytes().into())
    }
    fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        String::from_utf8(state.bytes()?.into()).map_err(|e| e.to_string())
    }
}

impl Keep for Duration {
    fn write(&self, _: &mut Out) -> State {
        State::Number(self.as_micros() as i64)
    }
    fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        Ok(Duration::from_micros(state.number()?.max(0) as u64))
    }
}

/// How long ago it was. Handing over takes so little that it doesn't matter.
impl Keep for Instant {
    fn write(&self, _: &mut Out) -> State {
        let now = Instant::now();
        let ago = now.saturating_duration_since(*self).as_micros() as i64;
        State::Number(ago - self.saturating_duration_since(now).as_micros() as i64)
    }
    fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
        let (now, ago) = (Instant::now(), state.number()?);
        let by = Duration::from_micros(ago.unsigned_abs());
        Ok(if ago < 0 { now + by } else { now.checked_sub(by).unwrap_or(now) })
    }
}

impl<T: Keep> Keep for Option<T> {
    fn write(&self, out: &mut Out) -> State {
        State::List(self.iter().map(|v| v.write(out)).collect())
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        state.list()?.first().map(|s| T::read(s, from)).transpose()
    }
}

impl<T: Keep> Keep for Box<T> {
    fn write(&self, out: &mut Out) -> State {
        (**self).write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        T::read(state, from).map(Box::new)
    }
}

macro_rules! lists {
    ($($t:ty, $list:ident => $parts:expr);*) => {
        $(impl<T: Keep> Keep for $t {
            fn write(&self, out: &mut Out) -> State {
                let $list = self;
                T::write_all($parts, out)
            }
            fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
                T::read_all(state, from).map(|all| all.into_iter().collect())
            }
        })*
    };
}
lists!(Vec<T>, all => &[all]; VecDeque<T>, all => &[all.as_slices().0, all.as_slices().1]);

impl<T: Keep + Ord> Keep for BTreeSet<T> {
    fn write(&self, out: &mut Out) -> State {
        State::List(self.iter().map(|v| v.write(out)).collect())
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        T::read_all(state, from).map(|all| all.into_iter().collect())
    }
}

impl<T: Keep, const N: usize> Keep for [T; N] {
    fn write(&self, out: &mut Out) -> State {
        T::write_all(&[self], out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        Vec::read(state, from)?.try_into().map_err(|v: Vec<T>| format!("{} instead of {N}", v.len()))
    }
}

macro_rules! maps {
    ($($map:ident: $($bound:ident)*;)*) => {$(
        impl<K: Keep $(+ $bound)*, V: Keep> Keep for $map<K, V> {
            fn write(&self, out: &mut Out) -> State {
                State::List(self.iter().flat_map(|(k, v)| [k.write(out), v.write(out)]).collect())
            }
            fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
                let (pairs, rest) = state.list()?.as_chunks();
                if !rest.is_empty() {
                    return Err("something has no value".into());
                }
                pairs.iter().map(|[k, v]| Ok((K::read(k, from)?, V::read(v, from)?))).collect()
            }
        }
    )*};
}
maps!(BTreeMap: Ord; HashMap: Eq Hash;);

macro_rules! tuples {
    ($(($($t:ident $i:tt),*))*) => {
        $(impl<$($t: Keep),*> Keep for ($($t,)*) {
            fn write(&self, out: &mut Out) -> State {
                State::List(vec![$(self.$i.write(out)),*])
            }
            fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
                let l = state.list()?;
                Ok(($($t::read(l.get($i).ok_or("a list is too short")?, from)?,)*))
            }
        })*
    };
}
tuples!((A 0) (A 0, B 1) (A 0, B 1, C 2) (A 0, B 1, C 2, D 3) (A 0, B 1, C 2, D 3, E 4));

/// Those that share something still do afterwards.
impl<T: Keep + 'static> Keep for Rc<T> {
    fn write(&self, out: &mut Out) -> State {
        let at = Rc::as_ptr(self).cast::<()>() as usize;
        if let Some(i) = out.known.get(&at) {
            return State::Number(*i as i64);
        }
        let i = out.shared.len();
        out.known.insert(at, i);
        out.shared.push(State::Number(0));
        out.shared[i] = (**self).write(out);
        State::Number(i as i64)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let i = state.number()? as usize;
        if let Some(made) = from.made.get(&i) {
            return made.clone().downcast().map_err(|_| "it is something else, too".into());
        }
        // Taken, so that something that contains itself is an error.
        let state = from.shared.get_mut(i).ok_or("something shared is missing")?;
        let state = std::mem::replace(state, State::Number(0));
        let made = Rc::new(T::read(&state, from)?);
        from.made.insert(i, made.clone());
        Ok(made)
    }
}

/// The same between threads.
impl<T: Keep + 'static> Keep for Arc<T> {
    fn write(&self, out: &mut Out) -> State {
        let at = Arc::as_ptr(self).cast::<()>() as usize;
        if let Some(i) = out.known.get(&at) {
            return State::Number(*i as i64);
        }
        let i = out.shared.len();
        out.known.insert(at, i);
        out.shared.push(State::Number(0));
        out.shared[i] = (**self).write(out);
        State::Number(i as i64)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let i = state.number()? as usize;
        if let Some(made) = from.made.get(&i) {
            return made.downcast_ref::<Arc<T>>().cloned().ok_or("it is something else, too".into());
        }
        let state = from.shared.get_mut(i).ok_or("something shared is missing")?;
        let state = std::mem::replace(state, State::Number(0));
        let made = Arc::new(T::read(&state, from)?);
        from.made.insert(i, Rc::new(made.clone()));
        Ok(made)
    }
}

impl<T: Keep> Keep for std::sync::Mutex<T> {
    fn write(&self, out: &mut Out) -> State {
        self.lock().unwrap_or_else(|e| e.into_inner()).write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        T::read(state, from).map(Into::into)
    }
}

impl<T: Keep> Keep for std::cell::OnceCell<T> {
    fn write(&self, out: &mut Out) -> State {
        State::List(self.get().iter().map(|v| v.write(out)).collect())
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        Ok(Option::<T>::read(state, from)?.map_or_else(Self::new, Into::into))
    }
}

impl<T: Keep> Keep for std::cell::RefCell<T> {
    fn write(&self, out: &mut Out) -> State {
        self.borrow().write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        T::read(state, from).map(Into::into)
    }
}

impl<T: Keep + Copy> Keep for std::cell::Cell<T> {
    fn write(&self, out: &mut Out) -> State {
        self.get().write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        T::read(state, from).map(Into::into)
    }
}

impl Keep for Handle {
    fn write(&self, out: &mut Out) -> State {
        out.handle(self.number())
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        from.handle(state)
    }
}

impl Keep for Channel {
    fn write(&self, out: &mut Out) -> State {
        out.handle(bwos::number_of(self))
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        from.handle(state).map(Channel::from_handle)
    }
}

impl Keep for bwos::Pipe {
    fn write(&self, out: &mut Out) -> State {
        out.handle(bwos::number_of(self))
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        bwos::Pipe::from_handle(from.handle(state)?).map_err(|e| e.to_string())
    }
}

/// What programs for apps of other systems have open, which they know by its number too.
#[cfg(unix)]
mod unix {
    use super::*;
    use bwos::gpu::SharedFence;
    use bwos::unix::{AppMemory, SystemVMemory};
    use std::ffi::OsString;
    use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::net::{UnixListener, UnixStream};

    macro_rules! descriptors {
        ($($t:ty),*) => {$(
            impl Keep for $t {
                fn write(&self, out: &mut Out) -> State {
                    out.handle(self.as_raw_fd().into())
                }
                fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
                    let number = from.handle(state)?.into_number();
                    // SAFETY: it was just given up.
                    Ok(unsafe { OwnedFd::from_raw_fd(number as i32) }.into())
                }
            }
        )*};
    }
    descriptors!(OwnedFd, UnixStream, UnixListener, bwos::unix::Listener);

    /// Paths of Unix are any bytes.
    impl Keep for PathBuf {
        fn write(&self, _: &mut Out) -> State {
            State::Bytes(self.as_os_str().as_bytes().into())
        }
        fn read(state: &State, _: &mut In) -> ::std::result::Result<Self, String> {
            Ok(OsString::from_vec(state.bytes()?.into()).into())
        }
    }

    impl Keep for std::fs::File {
        fn write(&self, out: &mut Out) -> State {
            out.handle(self.as_raw_fd().into())
        }
        fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
            OwnedFd::read(state, from).map(Into::into)
        }
    }

    impl Keep for AppMemory {
        fn write(&self, out: &mut Out) -> State {
            out.handle(self.as_fd().as_raw_fd().into())
        }
        fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
            AppMemory::new(OwnedFd::read(state, from)?).map_err(|e| e.to_string())
        }
    }

    impl Keep for SharedFence {
        fn write(&self, out: &mut Out) -> State {
            out.handle(self.as_raw_fd().into())
        }
        fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
            SharedFence::new(OwnedFd::read(state, from)?).map_err(|e| e.to_string())
        }
    }

    /// The next version attaches it again. If its app has ended in between it is empty.
    impl Keep for SystemVMemory {
        fn write(&self, out: &mut Out) -> State {
            (self.id(), self.is_writable()).write(out)
        }
        fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
            let (id, writable) = Keep::read(state, from)?;
            Ok(SystemVMemory::attach(id, writable).unwrap_or_else(|_| SystemVMemory::gone(id)))
        }
    }

    impl<T: Keep + AsFd> Keep for bwos::unix::Watch<T> {
        fn write(&self, out: &mut Out) -> State {
            self.0.write(out)
        }
        fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
            T::read(state, from).map(bwos::unix::Watch)
        }
    }
}

impl Keep for SharedMemory {
    fn write(&self, out: &mut Out) -> State {
        let (.., number, writable) = self.parts();
        State::List(vec![out.handle(number), writable.write(out)])
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let [number, writable] = state.list()? else { return Err("not memory".into()) };
        let access = if bool::read(writable, from)? { Access::ReadWrite } else { Access::ReadOnly };
        SharedMemory::open(from.handle(number)?, access).map_err(|e| e.to_string())
    }
}

impl Keep for bwos::Process {
    fn write(&self, out: &mut Out) -> State {
        let (id, handle) = self.numbers();
        State::List(vec![State::Number(id), out.handle(handle)])
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let [id, handle] = state.list()? else { return Err("not a process".into()) };
        let handle = from.handle(handle)?;
        bwos::Process::adopt(id.number()?, handle).map_err(|e| e.to_string())
    }
}

/// As a process, and then how it ends: a handle that will say it, or the code.
impl Keep for bwos::App {
    fn write(&self, out: &mut Out) -> State {
        let ((id, handle), end) = self.numbers();
        let end = State::List(end.map(|n| out.handle(n)).into_iter().collect());
        State::List(vec![State::Number(id), out.handle(handle), end, self.known_exit().write(out)])
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let list = state.list()?;
        let process = State::List(list.iter().take(2).cloned().collect());
        let keeper = bwos::Process::read(&process, from)?;
        // Older versions had no keepers.
        let [_, _, end, exit] = list else { return Ok(bwos::App::adopt(keeper, None, None)) };
        let end = end.list()?.first().map(|n| from.handle(n)).transpose()?;
        Ok(bwos::App::adopt(keeper, end, Keep::read(exit, from)?))
    }
}

impl Keep for bwos::gpu::Layout {
    fn write(&self, out: &mut Out) -> State {
        [self.width, self.height, self.offset, self.stride].write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let [width, height, offset, stride] = Keep::read(state, from)?;
        Ok(bwos::gpu::Layout { width, height, offset, stride })
    }
}

/// Found again by its path.
impl Keep for bwos::gpu::RenderDevice {
    fn write(&self, out: &mut Out) -> State {
        self.path().to_path_buf().write(out)
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        bwos::gpu::RenderDevice::at(&PathBuf::read(state, from)?).map_err(|e| e.to_string())
    }
}

/// See [`bwos::gpu::RenderDevice::adopt`] too.
impl Keep for bwos::gpu::GraphicsMemory {
    fn write(&self, out: &mut Out) -> State {
        State::List(vec![out.handle(bwos::number_of(self)), self.layout().write(out)])
    }
    fn read(state: &State, from: &mut In) -> ::std::result::Result<Self, String> {
        let [handle, layout] = state.list()? else { return Err("not graphics memory".into()) };
        let layout = Keep::read(layout, from)?;
        bwos::gpu::GraphicsMemory::receive(from.handle(handle)?, layout).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, PartialEq)]
    enum Shape {
        Nothing,
        Circle { radius: f64 },
        Text(String, u32),
    }
    crate::keep!(enum Shape { Nothing, Circle { radius }, Text(text, size) });

    #[derive(Debug)]
    struct Picture {
        shapes: Vec<Rc<Shape>>,
        names: BTreeMap<String, (i32, Option<u8>)>,
        title: String,
        drawn: bool,
    }
    crate::keep!(struct Picture { shapes, names, title = "none".into() } new { drawn: false });

    fn read<T: Keep>(state: &State, out: &Out) -> Result<T, String> {
        let handles = unsafe { Inherited::new([]) }.unwrap();
        T::read(state, &mut In { handles, shared: out.shared.clone(), made: BTreeMap::new(), large: None })
    }

    #[test]
    fn everything_comes_back() {
        let shared = Rc::new(Shape::Circle { radius: 1.5 });
        let shapes = vec![shared.clone(), Rc::new(Shape::Nothing), shared, Rc::new(Shape::Text("hé".into(), 7))];
        let names = BTreeMap::from([("a".into(), (-3, None)), ("b".into(), (i32::MIN, Some(255)))]);
        let was = Picture { shapes, names, title: "t".into(), drawn: true };
        let mut out = Out::default();
        let state = was.write(&mut out);
        let mut bytes = vec![];
        state.write(&mut bytes);
        assert_eq!(State::read(&mut &bytes[..], 0), Some(state.clone()));
        (0..bytes.len()).for_each(|n| assert_eq!(State::read(&mut &bytes[..n], 0), None));
        let is: Picture = read(&state, &out).unwrap();
        assert_eq!((&is.shapes, &is.names, &is.title, is.drawn), (&was.shapes, &was.names, &was.title, false));
        assert!(Rc::ptr_eq(&is.shapes[0], &is.shapes[2]) && !Rc::ptr_eq(&is.shapes[0], &is.shapes[1]));
    }

    #[test]
    fn memory_of_apps() {
        use bwos::unix::SystemVMemory;
        let id = unsafe { libc::shmget(libc::IPC_PRIVATE, 4096, libc::IPC_CREAT | 0o600) };
        let app = SystemVMemory::attach(id, true).unwrap();
        // Like apps do, so that nothing is left over if they crash.
        unsafe { libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut()) };
        let ours = SystemVMemory::attach(id, false).unwrap();
        let mut out = Out::default();
        let state = Keep::write(&ours, &mut out);
        // As when another program takes the place of this one.
        drop(ours);
        app.write(8, b"picture").unwrap();
        let next: SystemVMemory = read(&state, &out).unwrap();
        assert_eq!(next.read(8, 7).as_deref(), Some(&b"picture"[..]));
        drop((next, app));
        assert_eq!(read::<SystemVMemory>(&state, &out).unwrap().read(0, 1), None);
    }

    #[test]
    fn many_numbers() {
        let mut out = Out::default();
        let pixels = vec![1u32, u32::MAX, 3];
        let state = pixels.write(&mut out);
        assert_eq!(state.bytes().unwrap().len(), 12);
        assert_eq!(read(&state, &out), Ok(pixels.clone()));
        assert_eq!(read(&state, &out), Ok([1u32, u32::MAX, 3]));
        assert!(read::<Vec<u32>>(&State::Bytes(vec![1, 2, 3]), &out).is_err());
        // As they were written before.
        let old = State::List(pixels.iter().map(|p| State::Number(*p as i64)).collect());
        assert_eq!(read(&old, &out), Ok(pixels));
    }

    #[test]
    fn inside_of_a_library() {
        let shared = Rc::new(Shape::Circle { radius: 2.0 });
        let kept = Kept::new(&(vec![shared.clone(), shared], "a".to_string()));
        let mut out = Out::default();
        let state = kept.write(&mut out);
        let (shapes, text): (Vec<Rc<Shape>>, String) = read::<Kept>(&state, &out).unwrap().open().unwrap();
        assert!(Rc::ptr_eq(&shapes[0], &shapes[1]) && text == "a");
        assert!(read::<Kept>(&state, &out).unwrap().open::<Vec<String>>().is_err());
    }

    #[test]
    fn other_versions() {
        let State::Map(mut m) =
            (Picture { shapes: vec![], names: [].into(), title: "t".into(), drawn: true }).write(&mut Out::default())
        else {
            unreachable!()
        };
        m.insert("later".into(), State::Number(5));
        m.remove("title");
        let is: Picture = read(&State::Map(m.clone()), &Out::default()).unwrap();
        assert_eq!(is.title, "none");
        m.remove("names");
        assert_eq!(read::<Picture>(&State::Map(m), &Out::default()).unwrap_err(), "names is missing");
        assert!(read::<u8>(&State::Number(256), &Out::default()).is_err());
        assert_eq!(read::<u64>(&State::Number(-1), &Out::default()), Ok(u64::MAX));
        assert!(read::<Rc<u8>>(&State::Number(0), &Out::default()).is_err());
    }
}
