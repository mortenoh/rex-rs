#![doc = include_str!("../README.md")]

use std::collections::VecDeque;
use std::fmt;

const MAGIC: &[u8; 8] = b"rexstate";
const HEAD: usize = 32;

/// Something that can be saved, and restored in place.
pub trait State {
    fn state(&mut self, io: &mut Io<'_>);

    /// Does the same for many values. Numbers do this faster than one at a time.
    fn all(values: &mut [Self], io: &mut Io<'_>)
    where
        Self: Sized,
    {
        values.iter_mut().for_each(|v| v.state(io));
    }
}

enum Way<'a> {
    Out(Vec<u8>),
    In(&'a [u8]),
}

/// Where a state goes to or comes from.
pub struct Io<'a> {
    way: Way<'a>,
    /// Changes with the names, types and order of everything in the state.
    layout: u64,
    failed: bool,
    /// Leaves out what a console draws again in every frame.
    brief: bool,
}

const fn mix(mut hash: u64, bytes: &[u8]) -> u64 {
    let mut i = 0;
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u64).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    hash
}

const fn hash(bytes: &[u8]) -> u64 {
    mix(0xcbf2_9ce4_8422_2325, bytes)
}

impl<'a> Io<'a> {
    fn new(way: Way<'a>) -> Self {
        Self {
            way,
            layout: hash(b"1"),
            failed: false,
            brief: false,
        }
    }

    /// Notes what comes next. Only the macro needs this.
    #[doc(hidden)]
    pub fn note(&mut self, name: &str) {
        self.layout = mix(self.layout, name.as_bytes()).wrapping_add(1);
    }

    /// Makes loading fail, because the state does not fit.
    pub fn fail(&mut self) {
        self.failed = true;
    }

    /// Whether the pictures are left out.
    pub fn is_brief(&self) -> bool {
        self.brief
    }

    /// Whether this restores a state.
    pub fn is_loading(&self) -> bool {
        matches!(self.way, Way::In(_))
    }

    /// Writes these bytes, or replaces them. They become zero after a failure.
    fn bytes(&mut self, bytes: &mut [u8]) {
        match &mut self.way {
            Way::Out(out) => out.extend_from_slice(bytes),
            Way::In(rest) => {
                if let Some((now, later)) = rest.split_at_checked(bytes.len()) {
                    bytes.copy_from_slice(now);
                    *rest = later;
                } else {
                    bytes.fill(0);
                    self.failed = true;
                }
            }
        }
    }

    fn len(&mut self, len: usize) -> usize {
        let mut len = len as u64;
        len.state(self);
        match &self.way {
            // Every value takes at least one byte.
            Way::In(rest) if len > rest.len() as u64 => {
                self.failed = true;
                0
            }
            _ => len as usize,
        }
    }

    /// Writes the name of the current variant, or returns the saved one.
    #[doc(hidden)]
    pub fn variant(&mut self, name: &str) -> u64 {
        let mut name = hash(name.as_bytes());
        name.state(self);
        name
    }
}

#[doc(hidden)]
pub fn variant(name: &str) -> u64 {
    hash(name.as_bytes())
}

/// Why a state cannot be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Damaged,
    OtherGame,
    OtherVersion,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Damaged => "the saved state is damaged",
            Self::OtherGame => "the saved state belongs to another version of this game",
            Self::OtherVersion => "the saved state was made by another version of the emulator",
        })
    }
}

impl std::error::Error for Error {}

/// Returns the state of a console that runs this game.
pub fn save<S: State + ?Sized>(state: &mut S, game: &[u8]) -> Vec<u8> {
    let mut io = Io::new(Way::Out(vec![0; HEAD]));
    state.state(&mut io);
    let layout = io.layout;
    let Way::Out(mut out) = io.way else {
        unreachable!("only `new` sets the direction")
    };
    let sum = hash(&out[HEAD..]);
    out[..8].copy_from_slice(MAGIC);
    for (i, value) in [layout, hash(game), sum].into_iter().enumerate() {
        out[8 + i * 8..][..8].copy_from_slice(&value.to_le_bytes());
    }
    out
}

/// Restores a state that [`save`] returned for the same game. After an error, the console is
/// as it was before.
pub fn load<S: State + ?Sized>(state: &mut S, game: &[u8], saved: &[u8]) -> Result<(), Error> {
    let (head, body) = saved.split_at_checked(HEAD).ok_or(Error::Damaged)?;
    let numbers = head.as_chunks::<8>().0;
    let [magic, layout, of, sum] = [0, 1, 2, 3].map(|i| u64::from_le_bytes(numbers[i]));
    if magic != u64::from_le_bytes(*MAGIC) || sum != hash(body) {
        return Err(Error::Damaged);
    }
    if of != hash(game) {
        return Err(Error::OtherGame);
    }
    let before = save(state, game);
    if read(state, body, layout) {
        return Ok(());
    }
    let layout = u64::from_le_bytes(before.as_chunks::<8>().0[1]);
    let back = read(state, &before[HEAD..], layout);
    debug_assert!(back, "a state that was just saved can be restored");
    Err(Error::OtherVersion)
}

/// Writes the state to `out`, without any checks and without the pictures. This is much faster
/// than [`save`], for states that never leave the program.
pub fn note<S: State + ?Sized>(state: &mut S, out: &mut Vec<u8>) {
    out.clear();
    let mut io = Io::new(Way::Out(std::mem::take(out)));
    io.brief = true;
    state.state(&mut io);
    if let Way::Out(all) = io.way {
        *out = all;
    }
}

/// Goes back to what [`note`] has written for the same console. The picture appears with the
/// next frame. Returns false if the state does not fit, and the console is then unusable.
pub fn recall<S: State + ?Sized>(state: &mut S, noted: &[u8]) -> bool {
    let mut io = Io::new(Way::In(noted));
    io.brief = true;
    state.state(&mut io);
    !io.failed && matches!(io.way, Way::In([]))
}

fn read<S: State + ?Sized>(state: &mut S, body: &[u8], layout: u64) -> bool {
    let mut io = Io::new(Way::In(body));
    state.state(&mut io);
    !io.failed && io.layout == layout && matches!(io.way, Way::In([]))
}

macro_rules! numbers {
    ($($type:ident)*) => {$(
        impl State for $type {
            fn state(&mut self, io: &mut Io<'_>) {
                Self::all(std::slice::from_mut(self), io);
            }

            fn all(values: &mut [Self], io: &mut Io<'_>) {
                io.note(stringify!($type));
                for v in values {
                    let mut bytes = v.to_le_bytes();
                    io.bytes(&mut bytes);
                    *v = Self::from_le_bytes(bytes);
                }
            }
        }
    )*};
}

numbers!(u16 u32 u64 i8 i16 i32 i64 f32 f64);

impl State for u8 {
    fn state(&mut self, io: &mut Io<'_>) {
        Self::all(std::slice::from_mut(self), io);
    }

    fn all(values: &mut [Self], io: &mut Io<'_>) {
        io.note("u8");
        io.bytes(values);
    }
}

impl State for bool {
    fn state(&mut self, io: &mut Io<'_>) {
        let mut byte = u8::from(*self);
        byte.state(io);
        *self = byte != 0;
    }
}

impl State for usize {
    fn state(&mut self, io: &mut Io<'_>) {
        let mut number = *self as u64;
        number.state(io);
        *self = number as Self;
    }
}

impl<T: State> State for [T] {
    fn state(&mut self, io: &mut Io<'_>) {
        // Another length would shift everything that follows.
        let len = self.len();
        if io.len(len) == len {
            T::all(self, io);
        } else {
            io.fail();
        }
    }
}

impl<T: State, const N: usize> State for [T; N] {
    fn state(&mut self, io: &mut Io<'_>) {
        self.as_mut_slice().state(io);
    }
}

impl<T: State + ?Sized> State for Box<T> {
    fn state(&mut self, io: &mut Io<'_>) {
        (**self).state(io);
    }
}

impl<T: State + Default> State for Vec<T> {
    fn state(&mut self, io: &mut Io<'_>) {
        let len = io.len(self.len());
        self.resize_with(len, T::default);
        T::all(self, io);
    }
}

impl<T: State + Default> State for VecDeque<T> {
    fn state(&mut self, io: &mut Io<'_>) {
        let len = io.len(self.len());
        self.resize_with(len, T::default);
        T::all(self.make_contiguous(), io);
    }
}

impl<T: State + Default> State for Option<T> {
    fn state(&mut self, io: &mut Io<'_>) {
        let mut some = self.is_some();
        some.state(io);
        if !some {
            *self = None;
        } else {
            self.get_or_insert_with(T::default).state(io);
        }
    }
}

impl<A: State, B: State> State for (A, B) {
    fn state(&mut self, io: &mut Io<'_>) {
        self.0.state(io);
        self.1.state(io);
    }
}

impl<A: State, B: State, C: State> State for (A, B, C) {
    fn state(&mut self, io: &mut Io<'_>) {
        self.0.state(io);
        self.1.state(io);
        self.2.state(io);
    }
}

/// Implements [`State`] for a type. Every field has to be named, either as part of the state
/// or after `skip`:
///
/// - `state!(Cpu { a, pc } skip { speed })` for a struct
/// - `state!(Ppu { line } picture { screen } skip { quick })` for a struct with fields that
///   are drawn again in every frame. [`note`] leaves them out.
/// - `state!(enum Step { Idle {}, Copy { 0: left }, Draw { x: x } })` for an enum. Fields of
///   tuple variants are named by their numbers.
/// - `state!(fixed enum Chip { None {}, Mmc3 { 0: chip } })` for an enum whose variant the
///   game decides. Its fields need no default, and loading another variant fails.
#[macro_export]
macro_rules! state {
    (enum $type:ty { $($variant:ident { $($field:tt: $name:ident),* $(,)? }),* $(,)? }) => {
        impl $crate::State for $type {
            fn state(&mut self, io: &mut $crate::Io<'_>) {
                let now = match self {
                    $(Self::$variant { .. } => stringify!($variant),)*
                };
                let saved = io.variant(now);
                if io.is_loading() {
                    *self = match saved {
                        $(v if v == $crate::variant(stringify!($variant)) => {
                            Self::$variant { $($field: Default::default()),* }
                        })*
                        _ => return io.fail(),
                    };
                }
                match self {
                    $(Self::$variant { $($field: $name),* } => {
                        io.note(stringify!($variant));
                        $($crate::State::state($name, io);)*
                    })*
                }
            }
        }
    };
    (fixed enum $type:ty { $($variant:ident { $($field:tt: $name:ident),* $(,)? }),* $(,)? }) => {
        impl $crate::State for $type {
            fn state(&mut self, io: &mut $crate::Io<'_>) {
                let now = match self {
                    $(Self::$variant { .. } => stringify!($variant),)*
                };
                if io.variant(now) != $crate::variant(now) {
                    return io.fail();
                }
                match self {
                    $(Self::$variant { $($field: $name),* } => {
                        io.note(stringify!($variant));
                        $($crate::State::state($name, io);)*
                    })*
                }
            }
        }
    };
    ($type:ty { $($field:ident),* $(,)? } $(picture { $($drawn:ident),* $(,)? })? $(skip { $($skip:ident),* $(,)? })?) => {
        impl $crate::State for $type {
            fn state(&mut self, io: &mut $crate::Io<'_>) {
                let Self { $($field,)* $($($drawn,)*)? $($($skip: _,)*)? } = self;
                $(
                    io.note(stringify!($field));
                    $crate::State::state($field, io);
                )*
                $($(
                    if !io.is_brief() {
                        io.note(stringify!($drawn));
                        $crate::State::state($drawn, io);
                    }
                )*)?
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq)]
    enum Step {
        #[default]
        Idle,
        Copy(u8, bool),
        Draw {
            x: u16,
        },
    }
    state!(enum Step { Idle {}, Copy { 0: a, 1: b }, Draw { x: x } });

    #[derive(Clone, Debug, PartialEq)]
    enum Chip {
        Plain,
        Banked(Box<[u8; 3]>),
    }
    state!(fixed enum Chip { Plain {}, Banked { 0: banks } });

    #[derive(Clone, Debug, PartialEq)]
    struct Console {
        numbers: (u8, i64, f32),
        words: [u16; 40],
        ram: Box<[u8]>,
        queue: VecDeque<(f64, u8)>,
        maybe: Option<Option<u8>>,
        list: Vec<u32>,
        step: Step,
        chip: Chip,
        at: usize,
        host: u8,
    }
    state!(Console { numbers, words, ram, queue, maybe, list, step, chip, at } skip { host });

    fn console() -> Console {
        Console {
            numbers: (1, -2, 0.5),
            words: std::array::from_fn(|i| i as u16 * 999),
            ram: (0..200).collect(),
            queue: [(1.5, 3), (2.5, 4)].into(),
            maybe: Some(None),
            list: vec![7; 3],
            step: Step::Copy(9, true),
            chip: Chip::Banked(Box::new([1, 2, 3])),
            at: 12,
            host: 1,
        }
    }

    fn other() -> Console {
        Console {
            numbers: (0, 0, 0.0),
            words: [0; 40],
            ram: vec![0; 200].into(),
            queue: VecDeque::new(),
            maybe: None,
            list: vec![1; 9],
            step: Step::Draw { x: 3 },
            chip: Chip::Banked(Box::new([0; 3])),
            at: 0,
            host: 1,
        }
    }

    #[test]
    fn restores_everything() {
        let mut from = console();
        let saved = save(&mut from, b"game");
        assert_eq!(from, console(), "saving changes nothing");
        let mut to = other();
        load(&mut to, b"game", &saved).unwrap();
        assert_eq!(to, console());
    }

    #[test]
    fn refuses_what_does_not_fit_and_changes_nothing() {
        let saved = save(&mut console(), b"game");
        let mut to = other();
        assert_eq!(load(&mut to, b"other", &saved), Err(Error::OtherGame));
        for len in [0, 8, 31, 32, saved.len() - 1] {
            assert_eq!(load(&mut to, b"game", &saved[..len]), Err(Error::Damaged));
        }
        let mut damaged = saved.clone();
        damaged[100] ^= 1;
        assert_eq!(load(&mut to, b"game", &damaged), Err(Error::Damaged));
        assert_eq!(to, other());

        to.chip = Chip::Plain;
        let before = to.clone();
        assert_eq!(load(&mut to, b"game", &saved), Err(Error::OtherVersion));
        assert_eq!(to, before);
        to = other();
        to.ram = vec![5; 100].into();
        let before = to.clone();
        assert_eq!(load(&mut to, b"game", &saved), Err(Error::OtherVersion));
        assert_eq!(to, before);
    }

    #[test]
    fn a_note_leaves_out_the_picture() {
        #[derive(Default)]
        struct Ppu {
            line: u16,
            screen: Vec<u16>,
        }
        state!(Ppu { line } picture { screen });
        let screen = vec![5; 100];
        let mut ppu = Ppu { line: 7, screen };
        let mut noted = vec![1; 9];
        note(&mut ppu, &mut noted);
        assert_eq!(noted.len(), 2);
        assert!(save(&mut ppu, b"").len() > 200);
        (ppu.line, ppu.screen[0]) = (0, 6);
        assert!(recall(&mut ppu, &noted));
        assert_eq!((ppu.line, ppu.screen[0]), (7, 6));
        assert!(!recall(&mut ppu, &noted[..1]));
    }

    #[test]
    fn notices_other_fields_of_the_same_size() {
        #[derive(Default)]
        struct Old {
            a: u16,
            b: u16,
        }
        state!(Old { a, b });
        #[derive(Default)]
        struct New {
            b: u16,
            a: u16,
        }
        state!(New { b, a });
        let saved = save(&mut Old::default(), b"");
        let mut new = New { a: 1, b: 2 };
        assert_eq!(load(&mut new, b"", &saved), Err(Error::OtherVersion));
        assert_eq!((new.a, new.b), (1, 2));
    }
}
