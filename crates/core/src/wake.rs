//! Tells a touch of the mouse or the keyboard that is meant from one that
//! isn't. The screens stay black until the first one.

/// Milliseconds without any input until movement counts. Whoever turned the
/// screens black may still have a hand on the mouse. Keys count after this long.
const QUIET: u32 = 700;
/// Someone who keeps moving the mouse for this long wants the screens back.
const LONGEST: u64 = 3_000;
/// Some mice report a pixel now and then while they lie still.
const NUDGE: i32 = 10;
/// Such pixels must not add up over a whole night.
const FORGET: u32 = 2_000;

/// How things are at the moment.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    /// Milliseconds since the screens turned black.
    pub elapsed: u64,
    /// Milliseconds since the last input.
    pub quiet: u32,
    pub pointer: (i32, i32),
    /// A key or a button was pressed, or the wheel turned.
    pub pressed: bool,
}

#[derive(Debug, Default)]
pub struct Wake {
    /// Where the pointer was. `None` while input doesn't count yet.
    from: Option<(i32, i32)>,
}

impl Wake {
    pub fn is_ready(&self) -> bool {
        self.from.is_some()
    }

    /// Whether the screens should come back.
    pub fn look(&mut self, now: Look) -> bool {
        let Some(from) = self.from else {
            if now.quiet >= QUIET || now.elapsed >= LONGEST {
                self.from = Some(now.pointer);
            }
            // A new press is meant, even while the mouse still moves.
            return now.pressed && now.elapsed >= QUIET.into();
        };
        let moved =
            (now.pointer.0 - from.0).abs() >= NUDGE || (now.pointer.1 - from.1).abs() >= NUDGE;
        if !moved && now.quiet >= FORGET {
            self.from = Some(now.pointer);
        }
        moved || now.pressed
    }
}

/// The keys and mouse buttons. On some PCs one counts as held all the time,
/// because it is stuck or a program says so. It must not count as pressed.
#[derive(Debug)]
pub struct Keys {
    down: [bool; 255],
    /// Down since before this began.
    stuck: [bool; 255],
}

impl Keys {
    /// `state` is what Windows says about a key: the highest bit if it is down,
    /// and the lowest if it was pressed since the last time.
    pub fn new(state: impl Fn(u8) -> u16) -> Self {
        let mut down = [false; 255];
        for (key, down) in (0..=254).zip(&mut down).skip(1) {
            *down = state(key) & 0x8000 != 0;
        }
        Self { down, stuck: down }
    }

    /// Whether one was pressed since the last look.
    pub fn look(&mut self, state: impl Fn(u8) -> u16) -> bool {
        let mut pressed = false;
        // Each one has to be asked, as Windows then forgets that it was pressed.
        for key in 1..255_u8 {
            let (index, state) = (usize::from(key), state(key));
            let down = state & 0x8000 != 0;
            // One that is held repeats, which looks like more presses.
            pressed |= state != 0 && !self.down[index];
            self.down[index] = down;
            self.stuck[index] &= down;
        }
        pressed
    }

    /// Whether one that was pressed meanwhile is still down.
    pub fn any_held(&self) -> bool {
        let mut keys = self.down.iter().zip(&self.stuck);
        keys.any(|(down, stuck)| *down && !*stuck)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stuck_key_does_not_count() {
        const STUCK: u8 = 0x68;
        let only = |wanted: u8, how: u16| {
            move |key| match key {
                STUCK => 0x8000,
                key if key == wanted => how,
                _ => 0,
            }
        };
        let none = only(0, 0);
        let mut keys = Keys::new(none);
        assert!(!keys.look(none) && !keys.any_held());
        assert!(keys.look(only(0x41, 0x8001)) && keys.any_held());
        assert!(!keys.look(only(0x41, 0x8001)) && keys.any_held());
        assert!(!keys.look(only(0x41, 0x8000)) && keys.any_held());
        assert!(!keys.look(none) && !keys.any_held());
        // Too short for a look while it was down.
        assert!(keys.look(only(0x41, 1)) && !keys.any_held());
        // Let go and pressed again, it is as good as any other.
        assert!(!keys.look(|_| 0));
        assert!(keys.look(none) && keys.any_held());
    }

    const STILL: Look = Look {
        elapsed: 1_000,
        quiet: 1_000,
        pointer: (500, 500),
        pressed: false,
    };

    fn ready() -> Wake {
        let mut wake = Wake::default();
        assert!(!wake.look(STILL) && wake.is_ready());
        wake
    }

    #[test]
    fn the_click_that_started_it_does_not_end_it() {
        let mut wake = Wake::default();
        for elapsed in [0, 50, 600] {
            let hand = Look {
                elapsed,
                quiet: 10,
                pointer: (500 + elapsed as i32, 500),
                pressed: true,
            };
            assert!(!wake.look(hand) && !wake.is_ready());
        }
        // The mouse goes on moving, so that is meant.
        let hand = Look {
            elapsed: LONGEST,
            quiet: 0,
            ..STILL
        };
        let key = Look {
            elapsed: 800,
            pressed: true,
            ..hand
        };
        assert!(Wake::default().look(key));
        assert!(!wake.look(hand) && wake.is_ready());
        let pointer = (530, 500);
        assert!(wake.look(Look { pointer, ..hand }));
    }

    #[test]
    fn keys_and_movement_end_it() {
        let pressed = Look {
            pressed: true,
            ..STILL
        };
        assert!(ready().look(pressed));
        for pointer in [(500, 480), (512, 500), (-1500, 900)] {
            assert!(ready().look(Look { pointer, ..STILL }), "{pointer:?}");
        }
        assert!(!ready().look(STILL));
    }

    #[test]
    fn a_trembling_mouse_does_not() {
        let mut wake = ready();
        for step in 0..1_000 {
            // A pixel to the same side each time, with pauses in between.
            let pointer = (500 + step, 500);
            let moved = Look {
                quiet: 0,
                pointer,
                ..STILL
            };
            assert!(!wake.look(moved), "{step}");
            let quiet = FORGET;
            assert!(!wake.look(Look { quiet, ..moved }));
        }
    }
}
