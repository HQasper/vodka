//! The title's police lights where it makes them, for a Steam Controller
//! (2026): the light bar flasher of its pad effects, read in its own update.
//!
//! In the 1.0.2.1 image the PS5 build's light bar effects are nodes of a
//! graph the title runs on the Xbox build too (it sends their effects to the
//! pad, where larp reads them: `playstation::title_lightbar`). The flasher is
//! one (its vtable at `0x1465b4da0`, type hash `0x9451c547`). Its update
//! (slot 5, `0x14074aa40`; this, the effects' sink, the time in ms) shows its
//! data's first colour, then switches between its two colours every
//! `durations[index]` ms: its data at +8 (the durations at +0x10, one u32 per
//! index; the colours at +0x2c and +0x30, red, green, blue and a fourth byte),
//! the index at +0x24 (-1: off), the colour shown at +0x20, the last switch's
//! time at +0x28. A duration from 16 to 334 ms is moved to 15 or 335 ms (no
//! more than three flashes a second: [`duration`]). Its reset (slot 6,
//! `0x1456d5150`) sets the index to -1 and the time to 0.
//!
//! Test D18 read its durations as 1000, 850, 700, 550, 400, 250 and 6 ms, its
//! colours blue and red, and its index rising with the stars: the wanted
//! level less one. Test D19 found it starting again at the same index after
//! it stopped, within 20 ms of the game's whoop (`soundtap`) 14 times of 16:
//! it runs while the police know where the player is (from the first star),
//! the whoop says they see him. So the controller's police lights start with
//! the game's whoop, show the colour the flasher shows, and end when it stops.
//!
//! Test D21's two videos of the screen and the controller, set against
//! `play.log` by the controller's switches (within 0.05 s), found the
//! minimap's red and blue switching every 1.000 s on the pause map and every
//! 1.011 s while driving, the flasher every 0.86 s at two stars (0.85 s and
//! the rest of the frame it is due in): the two drift apart. Both look like a
//! switch on the first frame its time is up. So the lights may keep the
//! minimap's pace instead ([`MINIMAP_MS`]): a flasher of larp's own, on the
//! time the title gives its flasher's update, from that flasher's start.

use std::time::{Duration, Instant};

use super::steamcontroller::Shade;

/// Durations read per flasher (indices 0 to 6: the colours follow them).
const DURATIONS: usize = 7;
/// A flasher the title has not updated for this long is off (it updates its
/// pad effects every frame while they run; test D18 had one go 0.3 s without
/// an update mid-chase, a hitch of the game).
const STALE: Duration = Duration::from_secs(1);
/// After the game's whoop, the police see the player until their flasher
/// stops; this long for it to be on. In test D19 it was on 8 to 20 ms before
/// the whoop's first samples, but in D20 (21:15, the one chase whose light
/// did not come) the game whooped twice with it off, and it came 4.3 s after
/// the first and 2.2 s after the second.
const SEEN_GRACE: Duration = Duration::from_secs(5);
/// Flashers kept, and lines written about them.
const KEPT: usize = 16;
/// The minimap's time between switches, in the title's ms (test D21).
pub(super) const MINIMAP_MS: u32 = 1000;
const LOGGED: u32 = 400;

/// A flasher as the title left it after an update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Flasher {
    pub(super) index: i32,
    pub(super) durations: [u32; DURATIONS],
    pub(super) colours: [u32; 2],
    /// The colour it shows (one of `colours`).
    pub(super) shown: u32,
}

impl Flasher {
    /// Its time between switches now (ms), as the title takes it.
    pub(super) fn switch_ms(&self) -> Option<u32> {
        let index = usize::try_from(self.index).ok()?;
        self.durations.get(index).map(|&raw| duration(raw))
    }

    /// Whether it switches between red and blue.
    pub(super) fn police(&self) -> bool {
        matches!(
            (Shade::of(Some(rgb(self.colours[0]))), Shade::of(Some(rgb(self.colours[1])))),
            (Shade::Red, Shade::Blue) | (Shade::Blue, Shade::Red)
        )
    }

    /// Whether it runs as the police's: red and blue, at an index.
    pub(super) fn on(&self) -> bool {
        self.police() && self.index >= 0
    }
}

/// Red, green and blue of a colour as the title keeps them.
fn rgb(colour: u32) -> [u8; 3] {
    let [red, green, blue, _] = colour.to_le_bytes();
    [red, green, blue]
}

/// A duration as the title's flasher takes it: one from 16 to 334 ms goes to
/// the nearer of 15 and 335 (`0x14074ab10`).
pub(super) fn duration(raw: u32) -> u32 {
    match raw {
        16..=174 => 15,
        175..=334 => 335,
        _ => raw,
    }
}

/// What the flashers say ([`chase`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Chase {
    /// A police flasher on, updated just now: the player is wanted and the
    /// police know where he is.
    pub(super) on: bool,
    /// The colour the last one updated shows (red, green and blue), and its
    /// time between switches (ms).
    pub(super) colour: Option<[u8; 3]>,
    pub(super) switch_ms: Option<u32>,
    /// The colour at the minimap's pace ([`MINIMAP_MS`]: from the last
    /// police flasher's start, in its first colour).
    pub(super) paced: Option<[u8; 3]>,
    /// The title's time at its last flasher update (ms).
    pub(super) clock: Option<u32>,
    /// Police flashers started so far (from off, a reset, or no update for
    /// [`STALE`]).
    pub(super) starts: u32,
    /// Times a police flasher's index rose while it ran: the stars rose,
    /// more police are after the player.
    pub(super) rises: u32,
}

/// A flasher of larp's own at the minimap's pace, following one of the
/// title's: its first colour from that one's start, then the other one on
/// the first update [`MINIMAP_MS`] or more after its last switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pace {
    this: usize,
    colours: [u32; 2],
    second: bool,
    last: u32,
}

/// The flashers the title updated.
#[derive(Debug, Default)]
pub(super) struct Flashers {
    seen: Vec<(usize, Flasher, Instant)>,
    starts: u32,
    rises: u32,
    logged: u32,
    pace: Option<Pace>,
    clock: Option<u32>,
}

impl Flashers {
    /// The flasher at `this` after its update at `now`, the title's time
    /// `clock` (ms); a line for `play.log` when it is new, starts, or its
    /// index or colours changed.
    pub(super) fn note(
        &mut self,
        this: usize,
        flasher: Flasher,
        now: Instant,
        clock: u32,
    ) -> Option<String> {
        let at = self.seen.iter().position(|&(seen, ..)| seen == this);
        let before = at.map(|at| self.seen[at]);
        let started = flasher.on()
            && before.is_none_or(|(_, before, updated)| {
                !before.on() || now.saturating_duration_since(updated) >= STALE
            });
        if started {
            self.starts = self.starts.wrapping_add(1);
        } else if before.is_some_and(|(_, before, _)| before.on() && flasher.index > before.index) {
            self.rises = self.rises.wrapping_add(1);
        }
        self.clock = Some(clock);
        self.pace = match self.pace {
            _ if started => {
                Some(Pace { this, colours: flasher.colours, second: false, last: clock })
            }
            Some(pace) if pace.this == this && !flasher.on() => None,
            Some(mut pace) if pace.this == this => {
                if clock.wrapping_sub(pace.last) >= MINIMAP_MS {
                    pace.second = !pace.second;
                    pace.last = clock;
                }
                Some(pace)
            }
            other => other,
        };
        match at {
            Some(at) => self.seen[at] = (this, flasher, now),
            None => {
                if self.seen.len() >= KEPT {
                    let oldest = (0..self.seen.len()).min_by_key(|&at| self.seen[at].2)?;
                    self.seen.remove(oldest);
                }
                self.seen.push((this, flasher, now));
            }
        }
        let changed = started
            || before.is_none_or(|(_, before, _)| {
                before.index != flasher.index || before.colours != flasher.colours
            });
        (changed && self.logged < LOGGED).then(|| {
            self.logged += 1;
            describe(this, &flasher, started)
        })
    }

    /// The flasher at `this` was reset (off); a line for `play.log` when it
    /// was on.
    pub(super) fn reset(&mut self, this: usize) -> Option<String> {
        if self.pace.is_some_and(|pace| pace.this == this) {
            self.pace = None;
        }
        let seen = self.seen.iter_mut().find(|(seen, ..)| *seen == this)?;
        let was = seen.1.on();
        seen.1.index = -1;
        (was && self.logged < LOGGED).then(|| {
            self.logged += 1;
            format!("flasher {this:#x}: reset (off)")
        })
    }

    /// The flashers at `now`.
    pub(super) fn chase(&self, now: Instant) -> Chase {
        let last = self
            .seen
            .iter()
            .filter(|&&(_, flasher, updated)| {
                flasher.on() && now.saturating_duration_since(updated) < STALE
            })
            .max_by_key(|&&(.., updated)| updated);
        let paced = self.pace.filter(|pace| {
            self.seen.iter().any(|&(this, flasher, updated)| {
                this == pace.this && flasher.on() && now.saturating_duration_since(updated) < STALE
            })
        });
        Chase {
            on: last.is_some(),
            colour: last.map(|&(_, flasher, _)| rgb(flasher.shown)),
            switch_ms: last.and_then(|(_, flasher, _)| flasher.switch_ms()),
            paced: paced.map(|pace| rgb(pace.colours[usize::from(pace.second)])),
            clock: self.clock,
            starts: self.starts,
            rises: self.rises,
        }
    }
}

/// Whether the police see the player: from the game's whoop (test D19: the
/// police seeing him, "when the blue meter is full") until their flasher
/// stops. The flasher alone is not enough: it runs from the first star,
/// before they see him (test D16: red and blue "before the police got out
/// and spotted me, then the map was only red").
#[derive(Debug, Default)]
pub(super) struct Seen {
    on: bool,
    starts: u32,
    whooped: Option<Instant>,
}

impl Seen {
    /// At `now`, whether the game whooped since the last call and whether a
    /// police flasher is on: whether the police see the player, and how many
    /// times the game whooped.
    pub(super) fn update(&mut self, now: Instant, whooped: bool, flasher: bool) -> (bool, u32) {
        if whooped {
            self.on = true;
            self.starts = self.starts.wrapping_add(1);
            self.whooped = Some(now);
        }
        let grace = self.whooped.is_some_and(|at| now.saturating_duration_since(at) < SEEN_GRACE);
        if self.on && !flasher && !grace {
            self.on = false;
        }
        (self.on, self.starts)
    }
}

/// A flasher for `play.log`.
fn describe(this: usize, flasher: &Flasher, started: bool) -> String {
    let colour = |colour: u32| {
        let [red, green, blue] = rgb(colour);
        format!("#{red:02x}{green:02x}{blue:02x}")
    };
    let durations: Vec<String> = flasher.durations.iter().map(u32::to_string).collect();
    format!(
        "flasher {this:#x}: index {} ({}), colours {} {}, durations (ms) {}{}",
        flasher.index,
        flasher.switch_ms().map_or("off".to_owned(), |ms| format!("{ms} ms a switch")),
        colour(flasher.colours[0]),
        colour(flasher.colours[1]),
        durations.join(" "),
        match (flasher.on(), started) {
            (true, true) => ": police, started",
            (true, false) => ": police",
            _ => "",
        },
    )
}

#[cfg(windows)]
pub(super) use hooks::{chase, install};

#[cfg(not(windows))]
pub(super) fn chase(_now: Instant) -> Option<Chase> {
    None
}

#[cfg(windows)]
mod hooks {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Instant;

    use super::{Chase, DURATIONS, Flasher, Flashers};

    /// The flasher's vtable, its update and reset slots and what they hold
    /// in the 1.0.2.1 image (relative to its base).
    const VTABLE_RVA: usize = 0x65b4da0;
    const VTABLE_FIRST_RVA: usize = 0x41c3f30;
    const UPDATE_SLOT_RVA: usize = 0x65b4dc8;
    const UPDATE_RVA: usize = 0x74aa40;
    const RESET_SLOT_RVA: usize = 0x65b4dd0;
    const RESET_RVA: usize = 0x56d5150;
    /// Its fields ([module docs](super)).
    const DATA: usize = 0x8;
    const SHOWN: usize = 0x20;
    const INDEX: usize = 0x24;
    const DURATIONS_AT: usize = 0x10;
    const COLOURS_AT: usize = 0x2c;

    static INSTALLED: AtomicBool = AtomicBool::new(false);
    static UPDATE: AtomicUsize = AtomicUsize::new(0);
    static RESET: AtomicUsize = AtomicUsize::new(0);
    static FLASHERS: Mutex<Flashers> = Mutex::new(Flashers {
        seen: Vec::new(),
        starts: 0,
        rises: 0,
        logged: 0,
        pace: None,
        clock: None,
    });

    /// The chase at `now`, or none when the flasher's update is not hooked
    /// (another build).
    pub(in super::super) fn chase(now: Instant) -> Option<Chase> {
        INSTALLED.load(Ordering::Acquire).then(|| flashers().chase(now))
    }

    fn flashers() -> std::sync::MutexGuard<'static, Flashers> {
        FLASHERS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Points the flasher's update and reset at [`update_hook`] and
    /// [`reset_hook`] (each runs the title's own first), when its vtable
    /// holds this build's functions; before the title runs.
    pub(in super::super) fn install() {
        if INSTALLED.load(Ordering::Acquire) {
            return;
        }
        let Some(base) = crate::runtime::main_image() else {
            return;
        };
        let size = crate::runtime::image_size(base);
        let held = |rva: usize| {
            // SAFETY: inside the mapped image (checked first); read-only data.
            (rva + 8 <= size)
                .then(|| unsafe { std::ptr::read_volatile((base + rva) as *const usize) })
        };
        if held(VTABLE_RVA) != Some(base + VTABLE_FIRST_RVA)
            || held(UPDATE_SLOT_RVA) != Some(base + UPDATE_RVA)
            || held(RESET_SLOT_RVA) != Some(base + RESET_RVA)
        {
            tracing::info!(
                "police lights: the title's light bar flasher is not this build's; a chase is found \
                 from the light bar's pace"
            );
            return;
        }
        UPDATE.store(base + UPDATE_RVA, Ordering::Release);
        RESET.store(base + RESET_RVA, Ordering::Release);
        // SAFETY: slots of the mapped image's vtable, checked above.
        let patched = unsafe {
            patch(base + UPDATE_SLOT_RVA, update_hook as *const () as usize)
                && patch(base + RESET_SLOT_RVA, reset_hook as *const () as usize)
        };
        if !patched {
            tracing::warn!("police lights: could not hook the title's light bar flasher");
            return;
        }
        INSTALLED.store(true, Ordering::Release);
        tracing::info!(
            "police lights: reading the title's light bar flasher (its update and reset), for the \
             Steam Controller (2026)'s chase"
        );
    }

    /// Writes `value` into the vtable slot at `slot`.
    ///
    /// # Safety
    /// `slot` is a slot of a vtable in the mapped image.
    unsafe fn patch(slot: usize, value: usize) -> bool {
        use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
        let size = std::mem::size_of::<usize>();
        let mut old = 0;
        // SAFETY: the slot is inside the mapped image.
        if unsafe { VirtualProtect(slot as *const _, size, PAGE_READWRITE, &mut old) } == 0 {
            return false;
        }
        // SAFETY: writable now.
        unsafe { std::ptr::write_volatile(slot as *mut usize, value) };
        // SAFETY: the page's protection back.
        unsafe { VirtualProtect(slot as *const _, size, old, &mut old) };
        true
    }

    /// The flasher's update: the title's, then what it left noted.
    unsafe extern "system" fn update_hook(this: usize, sink: usize, now: u32, extra: usize) {
        let update = UPDATE.load(Ordering::Acquire);
        // SAFETY: the slot held this function; the title's own arguments.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "system" fn(usize, usize, u32, usize)>(
                update,
            )(this, sink, now, extra);
        }
        if this == 0 {
            return;
        }
        // SAFETY: the flasher the title just updated, and its data, which
        // that update read ([module docs](super)).
        let flasher = unsafe {
            let data = std::ptr::read_volatile((this + DATA) as *const usize);
            if data == 0 {
                return;
            }
            Flasher {
                index: std::ptr::read_volatile((this + INDEX) as *const i32),
                durations: std::ptr::read_unaligned(
                    (data + DURATIONS_AT) as *const [u32; DURATIONS],
                ),
                colours: std::ptr::read_unaligned((data + COLOURS_AT) as *const [u32; 2]),
                shown: std::ptr::read_volatile((this + SHOWN) as *const u32),
            }
        };
        let line = flashers().note(this, flasher, Instant::now(), now);
        if let Some(line) = line {
            tracing::info!("police lights: the title's light bar {line}");
        }
    }

    /// The flasher's reset: the title's, then noted.
    unsafe extern "system" fn reset_hook(this: usize, extra: usize) {
        let reset = RESET.load(Ordering::Acquire);
        // SAFETY: the slot held this function; the title's own arguments.
        unsafe {
            std::mem::transmute::<usize, unsafe extern "system" fn(usize, usize)>(reset)(
                this, extra,
            );
        }
        let line = flashers().reset(this);
        if let Some(line) = line {
            tracing::info!("police lights: the title's light bar {line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red, green, blue and a fourth byte, as the title keeps them.
    const RED: u32 = u32::from_le_bytes([0xff, 0, 0, 0xff]);
    const BLUE: u32 = u32::from_le_bytes([0, 0, 0xff, 0xff]);

    fn flasher(index: i32) -> Flasher {
        Flasher {
            index,
            durations: [1000, 850, 700, 550, 400, 250, 6],
            colours: [BLUE, RED],
            shown: RED,
        }
    }

    #[test]
    fn durations_are_moved_as_the_title_moves_them() {
        assert_eq!(duration(15), 15);
        assert_eq!(duration(16), 15);
        assert_eq!(duration(174), 15);
        assert_eq!(duration(175), 335);
        assert_eq!(duration(334), 335);
        assert_eq!(duration(335), 335);
        assert_eq!(duration(714), 714);
    }

    #[test]
    fn a_red_and_blue_flasher_at_any_index_is_the_police() {
        assert!(flasher(0).on(), "one star (test D19: missed the first time at 1000 ms)");
        assert_eq!(flasher(0).switch_ms(), Some(1000));
        assert!(flasher(2).on());
        assert!(!flasher(-1).on(), "off");
        let other = Flasher { colours: [RED, RED], ..flasher(1) };
        assert!(!other.police() && !other.on(), "not red and blue");
    }

    /// Test D19: reset as the police lost the player, started again at the
    /// same index as they saw him again.
    #[test]
    fn starts_count_from_off_a_reset_or_a_pause_and_show_its_colour() {
        let mut flashers = Flashers::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let line = flashers.note(1, flasher(0), at(0), 0).expect("a new flasher is logged");
        assert!(line.ends_with(": police, started"), "{line}");
        let (red, blue_rgb) = (Some([0xff, 0, 0]), Some([0, 0, 0xff]));
        let chase = Chase {
            on: true,
            colour: red,
            switch_ms: Some(1000),
            paced: blue_rgb,
            clock: Some(0),
            starts: 1,
            rises: 0,
        };
        assert_eq!(flashers.chase(at(0)), chase);
        assert!(flashers.note(1, flasher(0), at(16), 16).is_none(), "nothing changed");
        let blue = Flasher { shown: BLUE, ..flasher(1) };
        let line = flashers.note(1, blue, at(33), 33).expect("its index changed");
        assert!(line.contains("index 1 (850 ms a switch)") && line.ends_with(": police"), "{line}");
        let chase = flashers.chase(at(33));
        let blue_one = Chase {
            on: true,
            colour: blue_rgb,
            switch_ms: Some(850),
            paced: blue_rgb,
            clock: Some(33),
            starts: 1,
            rises: 1,
        };
        assert_eq!(chase, blue_one, "the index rose: a rise of the stars");
        // Not updated for a while (a pause): off, and a start again.
        assert!(!flashers.chase(at(33) + STALE).on);
        assert!(flashers.chase(at(33) + STALE).paced.is_none(), "nor at the minimap's pace");
        assert!(flashers.note(1, blue, at(2000), 2000).is_some(), "a start is logged");
        assert_eq!(flashers.chase(at(2000)).starts, 2);
        // Back to one star, then two again: a rise.
        flashers.note(1, flasher(0), at(2016), 2016);
        flashers.note(1, blue, at(2033), 2033);
        assert_eq!(flashers.chase(at(2033)).rises, 2);
        // Reset by the title: off at once, and its next update a start.
        assert!(flashers.reset(1).is_some_and(|line| line.ends_with("reset (off)")));
        assert!(flashers.reset(1).is_none(), "off already");
        let off = Chase {
            on: false,
            colour: None,
            switch_ms: None,
            paced: None,
            clock: Some(2033),
            starts: 2,
            rises: 2,
        };
        assert_eq!(flashers.chase(at(2001)), off);
        flashers.note(1, Flasher { index: 3, ..blue }, at(2050), 2050);
        let restarted = flashers.chase(at(2050));
        assert_eq!((restarted.starts, restarted.rises), (3, 2), "a start higher is no rise");
    }

    /// Test D21's videos: the minimap switches every 1000 ms of the title's
    /// time, on the first frame that is due (1.000 s at a steady 60 frames a
    /// second, 1.011 s while driving), whatever the flasher's own pace.
    #[test]
    fn the_minimap_pace_switches_every_1000_ms_of_the_titles_clock_from_the_start() {
        let mut flashers = Flashers::default();
        let start = Instant::now();
        let blue_rgb = Some([0, 0, 0xff]);
        let red = Some([0xff, 0, 0]);
        // Frames of 17 ms on the title's clock from 5000 ms (it wraps too).
        let mut paced = Vec::new();
        for frame in 0..300u32 {
            let clock = 5000u32.wrapping_add(frame * 17);
            let at = start + Duration::from_millis(u64::from(frame) * 17);
            let shown = if frame % 100 < 50 { BLUE } else { RED };
            flashers.note(1, Flasher { shown, ..flasher(1) }, at, clock);
            paced.push((clock, flashers.chase(at).paced));
        }
        let switches: Vec<(u32, Option<[u8; 3]>)> =
            paced.windows(2).filter(|w| w[0].1 != w[1].1).map(|w| w[1]).collect();
        // Due at 1000 ms, on the first frame at or after it: 5000 + 59 * 17.
        assert_eq!(paced[0].1, blue_rgb, "the flasher's first colour at its start");
        assert_eq!(switches[0], (5000 + 59 * 17, red));
        assert_eq!(switches[1], (5000 + 118 * 17, blue_rgb), "from the last switch");
        assert_eq!(switches.len(), 5, "about 5 s");
        // The flasher stops: no pace; it starts again: from its first colour.
        let off = Flasher { index: -1, ..flasher(1) };
        let later = start + Duration::from_secs(6);
        flashers.note(1, off, later, 11_000);
        assert_eq!(flashers.chase(later).paced, None);
        flashers.note(1, flasher(1), later, 11_017);
        assert_eq!(flashers.chase(later).paced, blue_rgb);
        // A title clock that wraps keeps the pace.
        let mut wrap = Flashers::default();
        wrap.note(1, flasher(1), later, u32::MAX - 500);
        wrap.note(1, flasher(1), later, 600);
        assert_eq!(wrap.chase(later).paced, red, "1101 ms across the wrap");
    }

    #[test]
    fn the_police_see_the_player_from_the_whoop_until_the_flasher_stops() {
        let mut seen = Seen::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        // The first star: the flasher on, no whoop yet (the map only red).
        assert_eq!(seen.update(at(0), false, true), (false, 0));
        // The whoop: seen, at once, whatever the star (test D19: missed at one
        // and two stars).
        assert_eq!(seen.update(at(5000), true, true), (true, 1));
        assert_eq!(seen.update(at(9000), false, true), (true, 1));
        // Another car's whoop while seen: counted, still seen.
        assert_eq!(seen.update(at(9500), true, true), (true, 2));
        // The flasher stops (they lost him): not seen, at once after the grace.
        assert_eq!(seen.update(at(20_000), false, false), (false, 2));
        assert_eq!(seen.update(at(21_000), false, true), (false, 2), "no whoop, no lights");
        // A whoop a moment before the flasher starts again: seen through the
        // grace, then as long as the flasher runs.
        assert_eq!(seen.update(at(30_000), true, false), (true, 3));
        assert_eq!(seen.update(at(30_010), false, true), (true, 3));
        assert_eq!(seen.update(at(40_000), false, true), (true, 3));
        // A whoop with no flasher at all: over after the grace.
        assert_eq!(seen.update(at(50_000), false, false), (false, 3));
        assert_eq!(seen.update(at(60_000), true, false), (true, 4));
        assert_eq!(seen.update(at(60_000) + SEEN_GRACE, false, false), (false, 4));
    }

    /// Test D20 at 21:15: two whoops with the flasher off, 2.1 s apart, and
    /// the flasher on 2.2 s after the second (the light did not come).
    #[test]
    fn whoops_before_the_flasher_starts_are_seen() {
        let mut seen = Seen::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(seen.update(at(0), true, false), (true, 1));
        assert_eq!(seen.update(at(1500), false, false), (true, 1));
        assert_eq!(seen.update(at(2090), true, false), (true, 2));
        assert_eq!(seen.update(at(4300), false, true), (true, 2));
        assert_eq!(seen.update(at(20_000), false, true), (true, 2), "as long as it runs");
    }

    #[test]
    fn another_flasher_does_not_end_the_police_lights() {
        let mut flashers = Flashers::default();
        let now = Instant::now();
        flashers.note(1, flasher(1), now, 0);
        let other = Flasher { colours: [RED, u32::from_le_bytes([0, 0xff, 0, 0xff])], ..flasher(0) };
        flashers.note(2, other, now, 0);
        assert!(flashers.chase(now).paced.is_some(), "another flasher keeps the pace");
        assert!(flashers.chase(now).on);
    }
}
