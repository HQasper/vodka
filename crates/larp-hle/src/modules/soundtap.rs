//! The title's sounds as its audio decoder (`apu`) gives them out. Each sound
//! (an activated or reset decoder stream, up to its end) gets a fingerprint
//! of its first packet: the same each time the title plays that sound from
//! its start, in any session (the packet is the sound's own data).
//!
//! Two uses, for a Steam Controller (2026):
//! - Sounds to play ([`play`]): the samples of each sound of those
//!   fingerprints go, as the title decodes them, to the controller
//!   ([`take_feed`]), the way the phone's ringtone does; the starts of the
//!   cues among them are counted (the others only play). Test D19 found
//!   `cfa634b80cb0cea0` (two channels, about 3 s) decoded within 20 ms of the
//!   police's light bar flasher starting again, and in the game's mix at the
//!   same moment; test D20 played it and the owner heard the moment right,
//!   but no police car's whoop in it: it is the game's sting as the police
//!   see the player (a broadband hit and a noise tail of about 1.5 s). The
//!   police cars' own whoops came "1 or 2 seconds after" it, at times: the
//!   sounds of the game's siren bank (`steamcontroller::CAR_WHOOPS`). A
//!   sound to play that is not a cue and starts [`LOOP_STARTS`] times
//!   within [`LOOP_WINDOW`] is a siren's loop, not a whoop: it is not played
//!   again (the bank's yelp is a short sweep played every 0.27 s). With
//!   [`Others::Spotted`], of the others only a car's whoop as the police spot
//!   the player plays ([`Spotting`]); with [`Others::SpottedNear`] only one
//!   heard close by, each judged first ([`candidates`], [`judge`]: its first
//!   samples against the game's mix, `gameinput::nearness`).
//! - The test copy (`LARP_PHONE_RECORD`, [`arm`]): every sound while the
//!   player is wanted, written down (`sounds.csv`); the first 5 s of each
//!   sound to play, once; and of every sound of 0.25 s or more that begins
//!   from 0.5 s before to 3 s after one of the first [`EVENTS`] starts of a
//!   cue (an event), one channel at 24 kHz, to find the whoops.
//!
//! The game keeps its sounds in `audio.rpf` (28.5 GB, its table of contents
//! encrypted), but plays each one through the decoder larp provides, as a
//! sound of its own before any mixing.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// Samples kept of each sound, at [`RATE`]: 5 s.
const KEPT: usize = RATE as usize * 5;
/// The kept samples' rate: the decoder's 48 kHz halved.
pub const RATE: u32 = 24_000;
/// A sound still playing this long is reported anyway (a loop, a stream).
const LONG_FRAMES: u64 = 48_000 * 5;
/// The most sounds whose samples are given out.
const MOST: usize = 400;
/// A sound that begins this long before an event, or this long after it, is
/// near it (test D20: the police cars' whoops came 0.2 to 2 s after the
/// sting).
const BEFORE_EVENT: Duration = Duration::from_millis(500);
const AFTER_EVENT: Duration = Duration::from_millis(3000);
/// Events kept: the first starts of a cue while armed (test D21 kept six:
/// 134 MB of sounds).
const EVENTS: usize = 12;
/// The shortest sound given out near an event: 0.25 s at 48 kHz.
const EVENT_SHORTEST: u64 = 12_000;
/// The played sounds' samples waiting for the controller: 10 s at most.
const FEED_MOST: usize = 48_000 * 10;
/// The least loudness a played sound is taken to have: its samples are
/// divided by its loudest so far, but never by less than this.
const PEAK_FLOOR: f32 = 0.1;
/// A sound to play, not a cue, that starts this many times within
/// [`LOOP_WINDOW`] is a loop (tests D19 to D21: a whoop at most once in
/// 1.5 s, a chirp three times, the yelp's sweep 18 times).
const LOOP_STARTS: usize = 5;
const LOOP_WINDOW: Duration = Duration::from_millis(1500);
/// After a spotting (a cue, or [`spotted`]), the first other sound that
/// starts within this long is the spotting car's whoop (test D22: 0.4 to
/// 6 s after the sting or after the stars rose).
const SPOT_WINDOW: Duration = Duration::from_secs(10);
/// And the other sounds that start within this long of that one are that
/// car's too (test D22: a whoop is two or three of the siren bank's sounds
/// starting within 0.35 s, and at times a second one 0.4 to 1.3 s later).
const SPOT_WHOOP: Duration = Duration::from_millis(1500);
/// A sound waiting to be judged keeps this many samples at most (2 s).
const PENDING_MOST: usize = 96_000;

/// A sound the title played, as [`take`] gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    pub fingerprint: u64,
    pub channels: usize,
    /// When its first samples came out of the decoder.
    pub began: SystemTime,
    /// Its length so far, in seconds (at least [`LONG_FRAMES`]'s if `long`).
    pub seconds: f32,
    pub long: bool,
    /// Its first samples (one channel at [`RATE`]): for a sound to play the
    /// first time one of this fingerprint is reported, and for one near an
    /// event every time.
    pub samples: Option<Vec<i16>>,
    /// The event it is near (counted from 1) and when it began from that
    /// event's start (seconds), when its samples are given out for it.
    pub event: Option<(usize, f32)>,
}

/// The played sounds started so far, as [`take_feed`] counts them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Started {
    /// Cues: sounds that say something happened (the police seeing the
    /// player).
    pub cues: u32,
    /// The other sounds to play.
    pub others: u32,
    /// Other sounds to play that started away from a spotting
    /// ([`Spotting`]): not played.
    pub held: u32,
    /// And those at a spotting judged far off ([`judge`]): not played.
    pub far: u32,
}

/// Which of the other sounds to play play ([`play`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Others {
    /// All of them.
    #[default]
    All,
    /// A car's whoop as the police spot the player ([`Spotting`]).
    Spotted,
    /// And only one judged near first ([`candidates`], [`judge`]).
    SpottedNear,
}

/// What becomes of another sound to play as it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admit {
    Play,
    /// Played if it is judged near.
    Judge,
    No,
}

/// A sound at a spotting, waiting to be judged near or far: its samples
/// (one channel, 48 kHz) so far, and where it plays from.
#[derive(Debug)]
struct Pending {
    fingerprint: u64,
    began: SystemTime,
    samples: Vec<f32>,
    key: (usize, u32),
    /// Whether it ended.
    done: bool,
}

/// A sound to judge ([`candidates`]): its first samples (one channel,
/// 48 kHz) and when it began.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: u64,
    pub fingerprint: u64,
    pub began: SystemTime,
    pub samples: Vec<f32>,
}

/// Which of the other sounds to play play: all, or (`only`) a car's whoop as
/// the police spot the player: the first that starts within [`SPOT_WINDOW`]
/// of a spotting, and those that start within [`SPOT_WHOOP`] of it (the
/// owner, D22: "only want the whoops ... when a cop car spots you, or a new
/// car is after you", not each car's whoop through a chase).
#[derive(Debug, Default)]
struct Spotting {
    others: Others,
    /// The last spotting, until a sound is played for it.
    since: Option<SystemTime>,
    /// The first sound played for the last spotting.
    whoop: Option<SystemTime>,
}

impl Spotting {
    /// The police spotted the player at `at`.
    fn open(&mut self, at: SystemTime) {
        self.since = Some(at);
    }

    /// What becomes of a sound that began at `began`.
    fn admits(&mut self, began: SystemTime) -> Admit {
        let within = |from: Option<SystemTime>, span: Duration| {
            from.is_some_and(|from| began.duration_since(from).is_ok_and(|after| after < span))
        };
        if self.others == Others::All || within(self.whoop, SPOT_WHOOP) {
            return Admit::Play;
        }
        if !within(self.since, SPOT_WINDOW) {
            return Admit::No;
        }
        if self.others == Others::SpottedNear {
            return Admit::Judge;
        }
        self.near(began);
        Admit::Play
    }

    /// The sound that began at `began` is the spotting car's: it and those
    /// within [`SPOT_WHOOP`] of it play.
    fn near(&mut self, began: SystemTime) {
        self.since = None;
        self.whoop = Some(began);
    }
}

/// A sound being decoded.
#[derive(Debug)]
struct Live {
    fingerprint: Option<u64>,
    channels: usize,
    began: SystemTime,
    frames: u64,
    /// Whether it began while armed: written down, its samples kept.
    keep: bool,
    samples: Vec<i16>,
    /// A sample waiting for its pair (the rate is halved by averaging).
    odd: Option<f32>,
    reported: bool,
    /// Where its next sample goes in the feed (counted from the feed's
    /// first sample ever), when it is played.
    played: Option<u64>,
    /// Its [`Pending`] while it waits to be judged.
    judging: Option<u64>,
}

#[derive(Debug, Default)]
struct Tap {
    live: HashMap<(usize, u32), Live>,
    kept: HashSet<u64>,
    done: Vec<Sound>,
    /// The sounds to play, and whether each is a cue.
    play: HashMap<u64, bool>,
    /// Each played sound's loudest sample so far.
    peaks: HashMap<u64, f32>,
    /// The played sounds, mixed to one channel at 48 kHz, each divided by
    /// its loudest; `feed_base` samples were taken before its first.
    feed: VecDeque<f32>,
    feed_base: u64,
    /// Played sounds started so far.
    started: Started,
    /// The last starts of each sound to play that is not a cue, and those
    /// found to be loops (not played).
    recent: HashMap<u64, VecDeque<SystemTime>>,
    looped: HashSet<u64>,
    events: Vec<SystemTime>,
    spotting: Spotting,
    /// The sounds waiting to be judged, by their ids, and the next id.
    pending: HashMap<u64, Pending>,
    next_id: u64,
}

static ARMED: AtomicBool = AtomicBool::new(false);
static PLAYING: AtomicBool = AtomicBool::new(false);
/// Whether any sound is being followed: the decoder's quick way out.
static FOLLOWING: AtomicBool = AtomicBool::new(false);
static TAP: Mutex<Option<Tap>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut Tap) -> T) -> T {
    let mut tap = TAP.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let tap = tap.get_or_insert_with(Tap::default);
    let out = f(tap);
    FOLLOWING.store(!tap.live.is_empty(), Ordering::Release);
    out
}

/// Sounds that start from now on are written down (`on`), or none more.
pub fn arm(on: bool) {
    ARMED.store(on, Ordering::Release);
}

/// Sounds of these fingerprints (0 for none) go to [`take_feed`] as they
/// are decoded, from the next one on: `cues`, whose starts are counted, and
/// `others`, which of them as `which` says.
pub fn play(cues: &[u64], others: &[u64], which: Others) {
    let set: HashMap<u64, bool> = (others.iter().map(|&f| (f, false)))
        .chain(cues.iter().map(|&f| (f, true)))
        .filter(|&(f, _)| f != 0)
        .collect();
    let on = !set.is_empty();
    if on || PLAYING.load(Ordering::Acquire) {
        with(|tap| {
            if tap.play != set {
                tap.play = set;
            }
            if tap.spotting.others != which {
                tap.spotting = Spotting { others: which, ..Spotting::default() };
                tap.pending.clear();
                tap.live.values_mut().for_each(|live| live.judging = None);
            }
        });
    }
    PLAYING.store(on, Ordering::Release);
}

/// The police spotted the player again without a cue (more of them after
/// him: the stars rose): a car's whoop may play ([`Spotting`]).
pub fn spotted() {
    with(|tap| tap.spotting.open(SystemTime::now()));
}

/// The sounds waiting to be judged with `least` samples or more (or ended
/// shorter), their first `least`.
pub fn candidates(least: usize) -> Vec<Candidate> {
    with(|tap| {
        let mut ready: Vec<Candidate> = tap
            .pending
            .iter()
            .filter(|(_, p)| p.done || p.samples.len() >= least)
            .map(|(&id, p)| Candidate {
                id,
                fingerprint: p.fingerprint,
                began: p.began,
                samples: p.samples[..p.samples.len().min(least)].to_vec(),
            })
            .collect();
        ready.sort_by_key(|c| c.id);
        ready
    })
}

/// The sound `id` waiting to be judged is near (it plays from now on, from
/// its start: its samples so far go where the feed was last taken) or far
/// (it does not).
pub fn judge(id: u64, near: bool) {
    with(|tap| {
        let Some(pending) = tap.pending.remove(&id) else {
            return;
        };
        let live = tap.live.get_mut(&pending.key).filter(|live| live.judging == Some(id));
        if !near {
            tap.started.far = tap.started.far.wrapping_add(1);
            if let Some(live) = live {
                live.judging = None;
            }
            return;
        }
        tap.spotting.near(pending.began);
        tap.started.others = tap.started.others.wrapping_add(1);
        let loudest = pending.samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        let peak = tap.peaks.entry(pending.fingerprint).or_insert(PEAK_FLOOR);
        *peak = peak.max(loudest);
        let scale = 1.0 / *peak;
        let at = tap.feed_base;
        let samples = pending.samples.iter().map(|sample| sample * scale);
        let next = mix_into(&mut tap.feed, &mut tap.feed_base, at, samples);
        if let Some(live) = live {
            live.judging = None;
            live.played = Some(next);
        }
    });
}

/// Mixes `samples` into `feed` from the feed's sample `at` (counted from its
/// first ever: `base` were taken before its first); where the next goes.
fn mix_into(
    feed: &mut VecDeque<f32>,
    base: &mut u64,
    at: u64,
    samples: impl Iterator<Item = f32>,
) -> u64 {
    let mut i = at.saturating_sub(*base) as usize;
    for sample in samples {
        while feed.len() < i {
            feed.push_back(0.0);
        }
        match feed.get_mut(i) {
            Some(slot) => *slot += sample,
            None => feed.push_back(sample),
        }
        i += 1;
    }
    let next = *base + i as u64;
    while feed.len() > FEED_MOST {
        feed.pop_front();
        *base += 1;
    }
    next
}

/// The decoder's stream `stream` of `connection` was activated or reset:
/// its next samples begin a sound.
pub fn started(connection: usize, stream: u32, channels: usize) {
    let armed = ARMED.load(Ordering::Acquire);
    let playing = PLAYING.load(Ordering::Acquire);
    if !armed && !playing && !FOLLOWING.load(Ordering::Acquire) {
        return;
    }
    with(|tap| {
        tap.finish((connection, stream));
        if armed || playing {
            tap.live.insert((connection, stream), Live::new(channels, armed));
        }
    });
}

/// The stream was deactivated: its sound ended.
pub fn ended(connection: usize, stream: u32) {
    if FOLLOWING.load(Ordering::Acquire) {
        with(|tap| tap.finish((connection, stream)));
    }
}

/// The stream's packet `packet` came out as `frames` (interleaved,
/// `channels` of them, 48 kHz).
pub fn decoded(connection: usize, stream: u32, packet: &[u8], frames: &[f32], channels: usize) {
    if FOLLOWING.load(Ordering::Acquire) {
        with(|tap| tap.add((connection, stream), packet, frames, channels));
    }
}

/// The sounds written down that ended (or have played for a while) since
/// the last call.
pub fn take() -> Vec<Sound> {
    with(|tap| {
        let long: Vec<(usize, u32)> = tap
            .live
            .iter()
            .filter(|(_, live)| live.keep && !live.reported && live.frames >= LONG_FRAMES)
            .map(|(&key, _)| key)
            .collect();
        for key in long {
            if let Some(mut live) = tap.live.remove(&key) {
                if let Some(sound) = tap.report(&mut live) {
                    tap.done.push(sound);
                }
                tap.live.insert(key, live);
            }
        }
        std::mem::take(&mut tap.done)
    })
}

/// The played sounds' samples since the last call, appended to `out` (one
/// channel at 48 kHz, each sound divided by its loudest so far: at most 1
/// apart from where two overlap), and how many played sounds have started.
pub fn take_feed(out: &mut Vec<f32>) -> Started {
    with(|tap| {
        let count = tap.feed.len();
        out.extend(tap.feed.drain(..));
        tap.feed_base += count as u64;
        tap.started
    })
}

/// FNV-1a over `bytes`.
pub fn fingerprint(bytes: &[u8], channels: usize) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ channels as u64;
    for &byte in bytes {
        hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

impl Live {
    fn new(channels: usize, keep: bool) -> Self {
        Self {
            fingerprint: None,
            channels: channels.max(1),
            began: SystemTime::now(),
            frames: 0,
            keep,
            samples: Vec::new(),
            odd: None,
            reported: false,
            played: None,
            judging: None,
        }
    }

    fn add(&mut self, packet: &[u8], frames: &[f32], channels: usize) {
        if self.fingerprint.is_none() {
            self.fingerprint = Some(fingerprint(packet, channels));
            self.began = SystemTime::now();
            self.channels = channels;
        }
        let count = frames.len() / channels;
        self.frames = self.frames.saturating_add(count as u64);
        if !self.keep {
            return;
        }
        for frame in frames.chunks_exact(channels) {
            if self.samples.len() >= KEPT {
                break;
            }
            let mono = frame.iter().sum::<f32>() / channels as f32;
            match self.odd.take() {
                None => self.odd = Some(mono),
                Some(first) => {
                    let sample = (0.5 * (first + mono)).clamp(-1.0, 1.0) * 32767.0;
                    self.samples.push(sample.round() as i16);
                }
            }
        }
    }
}

impl Tap {
    /// A packet of the sound on `key`, if one is followed there. A played
    /// sound's first samples go where the feed was last taken (the decoder
    /// gives each sound its next packet in the same pass), the rest after
    /// its own.
    fn add(&mut self, key: (usize, u32), packet: &[u8], frames: &[f32], channels: usize) {
        let channels = channels.max(1);
        let Tap {
            live,
            play,
            peaks,
            feed,
            feed_base,
            started,
            events,
            recent,
            looped,
            spotting,
            pending,
            next_id,
            ..
        } = self;
        let Some(live) = live.get_mut(&key) else {
            return;
        };
        let first = live.fingerprint.is_none();
        live.add(packet, frames, channels);
        let Some(fingerprint) = live.fingerprint else {
            return;
        };
        if first && let Some(&cue) = play.get(&fingerprint) {
            if cue {
                live.played = Some(*feed_base);
                started.cues = started.cues.wrapping_add(1);
                spotting.open(live.began);
                if live.keep && events.len() < EVENTS {
                    events.push(live.began);
                }
            } else if !looped.contains(&fingerprint) {
                let starts = recent.entry(fingerprint).or_default();
                let began = live.began;
                starts.retain(|&at| began.duration_since(at).unwrap_or_default() < LOOP_WINDOW);
                starts.push_back(began);
                if starts.len() >= LOOP_STARTS {
                    looped.insert(fingerprint);
                    tracing::info!(
                        fingerprint = format_args!("{fingerprint:016x}"),
                        "soundtap: a sound to play started {LOOP_STARTS} times in 1.5 s: a loop, \
                         not played from now on"
                    );
                } else {
                    match spotting.admits(began) {
                        Admit::Play => {
                            live.played = Some(*feed_base);
                            started.others = started.others.wrapping_add(1);
                        }
                        Admit::Judge => {
                            let id = *next_id;
                            *next_id += 1;
                            let waiting = Pending {
                                fingerprint,
                                began,
                                samples: Vec::new(),
                                key,
                                done: false,
                            };
                            pending.insert(id, waiting);
                            live.judging = Some(id);
                        }
                        Admit::No => started.held = started.held.wrapping_add(1),
                    }
                }
            }
        }
        let mono = |frame: &[f32]| frame.iter().sum::<f32>() / channels as f32;
        if let Some(waiting) = live.judging.and_then(|id| pending.get_mut(&id)) {
            let room = PENDING_MOST.saturating_sub(waiting.samples.len());
            waiting.samples.extend(frames.chunks_exact(channels).take(room).map(mono));
            return;
        }
        let Some(at) = live.played else {
            return;
        };
        let loudest = frames.chunks_exact(channels).map(|f| mono(f).abs()).fold(0.0, f32::max);
        let peak = peaks.entry(fingerprint).or_insert(PEAK_FLOOR);
        *peak = peak.max(loudest);
        let scale = 1.0 / *peak;
        let samples = frames.chunks_exact(channels).map(|frame| mono(frame) * scale);
        live.played = Some(mix_into(feed, feed_base, at, samples));
    }

    /// The sound on `key` ended, if one was followed there.
    fn finish(&mut self, key: (usize, u32)) {
        let Some(mut live) = self.live.remove(&key) else {
            return;
        };
        if let Some(waiting) = live.judging.and_then(|id| self.pending.get_mut(&id)) {
            waiting.done = true;
        }
        if let Some(sound) = self.report(&mut live) {
            self.done.push(sound);
        }
    }

    /// `live` as reported once, when written down (none before its first
    /// samples).
    fn report(&mut self, live: &mut Live) -> Option<Sound> {
        let fingerprint = live.fingerprint?;
        if live.reported || !live.keep {
            return None;
        }
        live.reported = true;
        let event = self.event(live.began).filter(|_| live.frames >= EVENT_SHORTEST);
        let first = self.play.contains_key(&fingerprint)
            && self.kept.len() < MOST
            && self.kept.insert(fingerprint);
        Some(Sound {
            fingerprint,
            channels: live.channels,
            began: live.began,
            seconds: live.frames as f32 / 48_000.0,
            long: live.frames >= LONG_FRAMES,
            samples: (first || event.is_some()).then(|| std::mem::take(&mut live.samples)),
            event,
        })
    }

    /// The last event a sound that began at `began` is near, and when it
    /// began from that event's start (seconds).
    fn event(&self, began: SystemTime) -> Option<(usize, f32)> {
        self.events.iter().enumerate().rev().find_map(|(at, &event)| {
            let from = match began.duration_since(event) {
                Ok(after) => (after <= AFTER_EVENT).then_some(after.as_secs_f32()),
                Err(before) => {
                    let before = before.duration();
                    (before <= BEFORE_EVENT).then_some(-before.as_secs_f32())
                }
            };
            from.map(|from| (at + 1, from))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tap is process-wide (and `apu`'s tests may decode at the same
    /// time): one test drives it all, on its own connections, and looks at
    /// its own fingerprints only.
    #[test]
    fn sounds_are_played_and_kept_by_fingerprint() {
        let (connection, other) = (0x51_0000, 0x52_0000);
        let mine = |sounds: Vec<Sound>, prints: &[u64]| -> Vec<Sound> {
            sounds.into_iter().filter(|s| prints.contains(&s.fingerprint)).collect()
        };
        let whoop = fingerprint(&[9, 9, 9], 2);
        let noise = fingerprint(&[3], 1);
        // Nothing followed: no feed.
        started(connection, 1, 2);
        decoded(connection, 1, &[9, 9, 9], &[0.5; 960], 2);
        ended(connection, 1);
        let mut feed = Vec::new();
        let plays = take_feed(&mut feed);
        assert!(feed.is_empty());
        // Played: the whoop's samples, one channel, divided by its loudest
        // (never by less than PEAK_FLOOR), armed or not; another sound not.
        let car = fingerprint(&[8, 8], 1);
        play(&[whoop, 0], &[car], Others::All);
        started(connection, 1, 2);
        let tone: Vec<f32> = (0..960).map(|i| if i % 2 == 0 { 0.5 } else { 0.25 }).collect();
        decoded(connection, 1, &[9, 9, 9], &tone, 2);
        started(connection, 2, 1);
        decoded(connection, 2, &[3], &[0.05; 480], 1);
        let one = Started { cues: plays.cues.wrapping_add(1), ..plays };
        assert_eq!(take_feed(&mut feed), one, "one cue started");
        assert_eq!(feed.len(), 480);
        assert!(feed.iter().all(|&s| (s - 1.0).abs() < 1e-6), "0.375 over its loudest");
        // A second whoop while the first plays: mixed in where the feed was
        // last taken, alongside the first's next packet.
        decoded(connection, 1, &[1], &tone, 2);
        started(other, 7, 2);
        decoded(other, 7, &[9, 9, 9], &tone[..480], 2);
        feed.clear();
        let two = Started { cues: plays.cues.wrapping_add(2), ..plays };
        assert_eq!(take_feed(&mut feed), two);
        assert_eq!(feed.len(), 480);
        assert!((feed[0] - 2.0).abs() < 1e-6 && (feed[239] - 2.0).abs() < 1e-6, "{}", feed[0]);
        assert!((feed[240] - 1.0).abs() < 1e-6, "the second one's 240 frames only");
        ended(connection, 1);
        ended(other, 7);
        ended(connection, 2);
        // A police car's whoop (not a cue): played, its start not a cue's.
        started(connection, 8, 1);
        decoded(connection, 8, &[8, 8], &[0.4; 240], 1);
        ended(connection, 8);
        feed.clear();
        let car_too = Started { others: two.others.wrapping_add(1), ..two };
        assert_eq!(take_feed(&mut feed), car_too, "played, not a cue");
        assert!(feed.len() == 240 && feed.iter().all(|&s| (s - 1.0).abs() < 1e-6));
        // Started again and again at once (a siren's loop): played four
        // times in all, then not from the fifth start on.
        for _ in 0..5 {
            started(connection, 8, 1);
            decoded(connection, 8, &[8, 8], &[0.4; 240], 1);
            ended(connection, 8);
        }
        feed.clear();
        let looped = Started { others: two.others.wrapping_add(4), ..two };
        assert_eq!(take_feed(&mut feed), looped, "the fifth start in 1.5 s is a loop");
        assert_eq!(feed.len(), 240, "the plays mixed where the feed was taken");
        started(connection, 8, 1);
        decoded(connection, 8, &[8, 8], &[0.4; 240], 1);
        ended(connection, 8);
        feed.clear();
        assert_eq!(take_feed(&mut feed), looped, "a loop stays off");
        assert!(feed.is_empty());
        // Spotted only: another car's whoop away from a spotting is held;
        // after a cue it plays.
        let other_car = fingerprint(&[8, 7], 1);
        play(&[whoop, 0], &[other_car], Others::Spotted);
        started(connection, 9, 1);
        decoded(connection, 9, &[8, 7], &[0.4; 240], 1);
        ended(connection, 9);
        let held = Started { held: looped.held.wrapping_add(1), ..looped };
        assert_eq!(take_feed(&mut feed), held, "held: no spotting");
        assert!(feed.is_empty());
        started(connection, 1, 2);
        decoded(connection, 1, &[9, 9, 9], &[0.2; 480], 2);
        ended(connection, 1);
        started(connection, 9, 1);
        decoded(connection, 9, &[8, 7], &[0.4; 240], 1);
        ended(connection, 9);
        let spotted = Started {
            cues: held.cues.wrapping_add(1),
            others: held.others.wrapping_add(1),
            ..held
        };
        assert_eq!(take_feed(&mut feed), spotted, "played after the cue");
        // Spotted and near: after a cue it waits to be judged. Judged far it
        // does not play; judged near its samples so far go where the feed
        // was taken, and the rest after them.
        play(&[whoop, 0], &[other_car], Others::SpottedNear);
        started(connection, 1, 2);
        decoded(connection, 1, &[9, 9, 9], &[0.2; 480], 2);
        ended(connection, 1);
        started(connection, 9, 1);
        decoded(connection, 9, &[8, 7], &[0.4; 240], 1);
        ended(connection, 9);
        let cue = Started { cues: spotted.cues.wrapping_add(1), ..spotted };
        feed.clear();
        assert_eq!(take_feed(&mut feed), cue, "the car's whoop waits");
        assert_eq!(feed.len(), 240, "the cue's samples only");
        let waiting = candidates(1_000);
        let first = waiting.iter().find(|c| c.fingerprint == other_car);
        let first = first.expect("it ended: judge it");
        assert_eq!(first.samples.len(), 240);
        judge(first.id, false);
        assert!(candidates(1_000).iter().all(|c| c.fingerprint != other_car), "judged");
        started(connection, 9, 1);
        decoded(connection, 9, &[8, 7], &[0.4; 240], 1);
        let waiting = candidates(100);
        let second = waiting.iter().find(|c| c.fingerprint == other_car).expect("100 samples");
        assert_eq!(second.samples.len(), 100);
        judge(second.id, true);
        decoded(connection, 9, &[1], &[0.4; 240], 1);
        ended(connection, 9);
        feed.clear();
        let near =
            Started { others: cue.others.wrapping_add(1), far: cue.far.wrapping_add(1), ..cue };
        assert_eq!(take_feed(&mut feed), near, "one far, one near");
        assert!(feed.len() == 480 && feed.iter().all(|&s| (s - 1.0).abs() < 1e-6), "both packets");
        play(&[whoop, 0], &[car], Others::All);
        // Armed: written down. Before any event a sound's samples are not
        // given out.
        arm(true);
        let short = fingerprint(&[7], 1);
        started(connection, 3, 1);
        decoded(connection, 3, &[3], &vec![0.1; 24_000], 1);
        ended(connection, 3);
        let sounds = mine(take(), &[whoop, noise]);
        assert_eq!(sounds.len(), 1);
        assert!(sounds[0].samples.is_none() && sounds[0].event.is_none(), "no event yet");
        // The sound to play: an event, its samples given out the first time;
        // then every sound of 0.25 s or more near it, each time, and not a
        // shorter one.
        started(connection, 1, 2);
        decoded(connection, 1, &[9, 9, 9], &vec![0.2; 9600], 2);
        ended(connection, 1);
        for _ in 0..2 {
            started(connection, 3, 1);
            decoded(connection, 3, &[3], &vec![0.1; 24_000], 1);
            ended(connection, 3);
        }
        started(connection, 6, 1);
        decoded(connection, 6, &[7], &[0.1; 480], 1);
        ended(connection, 6);
        started(connection, 1, 2);
        decoded(connection, 1, &[9, 9, 9], &[0.2; 960], 2);
        ended(connection, 1);
        let sounds = mine(take(), &[whoop, noise, short]);
        assert_eq!(sounds.len(), 5);
        assert_eq!(sounds[0].fingerprint, whoop);
        assert!((sounds[0].seconds - 0.1).abs() < 1e-4);
        assert_eq!(sounds[0].samples.as_ref().map(Vec::len), Some(2400), "0.1 s at 24 kHz");
        assert!(sounds[0].event.is_none(), "shorter than 0.25 s");
        for sound in &sounds[1..3] {
            assert_eq!(sound.samples.as_ref().map(Vec::len), Some(12_000), "0.5 s");
            let (event, from) = sound.event.expect("near the event");
            assert!(event >= 1 && (0.0..1.0).contains(&from), "{event} {from}");
        }
        assert!(sounds[3].samples.is_none() && sounds[3].event.is_none(), "too short");
        assert!(sounds[4].samples.is_none(), "the sound to play's given out already");
        // A long one near it is reported while it plays, once, with 5 s kept.
        let long = fingerprint(&[4], 1);
        started(connection, 4, 1);
        decoded(connection, 4, &[4], &vec![0.1; LONG_FRAMES as usize], 1);
        let sounds = mine(take(), &[long]);
        assert!(sounds.len() == 1 && sounds[0].long);
        assert_eq!(sounds[0].samples.as_ref().map(Vec::len), Some(KEPT));
        decoded(connection, 4, &[4], &[0.1; 480], 1);
        ended(connection, 4);
        assert!(mine(take(), &[long]).is_empty(), "reported already");
        // Disarmed: a sound followed to its end, a new one not written down.
        let (a, b) = (fingerprint(&[5], 1), fingerprint(&[6], 1));
        started(connection, 5, 1);
        decoded(connection, 5, &[5], &[0.1; 480], 1);
        arm(false);
        started(connection, 6, 1);
        decoded(connection, 6, &[6], &[0.1; 480], 1);
        ended(connection, 5);
        ended(connection, 6);
        let sounds = mine(take(), &[a, b]);
        assert_eq!(sounds.len(), 1);
        assert_eq!(sounds[0].fingerprint, a);
        play(&[], &[], Others::All);
        take_feed(&mut feed);
    }

    #[test]
    fn a_cars_whoop_plays_as_the_police_spot_the_player_only() {
        let at = |ms: u64| SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_000 + ms);
        let mut all = Spotting::default();
        assert_eq!(all.admits(at(0)), Admit::Play, "all of them");
        let mut spotting = Spotting { others: Others::Spotted, ..Spotting::default() };
        assert_eq!(spotting.admits(at(0)), Admit::No, "a car's whoop in a chase");
        spotting.open(at(1_000));
        assert_eq!(spotting.admits(at(900)), Admit::No, "before the spotting");
        // Test D22: 22:52:42, the sting, then a whoop of four sounds 0.4 s
        // later, another 1.3 s after that, more later in the chase.
        assert_eq!(spotting.admits(at(1_400)), Admit::Play, "the spotting car's whoop");
        assert_eq!(spotting.admits(at(1_560)), Admit::Play, "its other sounds");
        assert_eq!(spotting.admits(at(2_700)), Admit::Play, "its second whoop");
        assert_eq!(spotting.admits(at(2_900)), Admit::No, "1.5 s after its first sound");
        assert_eq!(spotting.admits(at(4_000)), Admit::No, "one whoop a spotting");
        // The stars rose: another car after him.
        spotting.open(at(20_000));
        assert_eq!(spotting.admits(at(26_000)), Admit::Play, "6 s later (test D22, 22:54:19)");
        spotting.open(at(40_000));
        assert_eq!(spotting.admits(at(50_000)), Admit::No, "10 s on: not that spotting's");
        assert_eq!(spotting.admits(at(50_100)), Admit::No);
    }

    /// Test D23: whoops at a spotting from cars far off or not heard.
    #[test]
    fn a_cars_whoop_at_a_spotting_is_judged_and_the_near_one_opens_its_whoop() {
        let at = |ms: u64| SystemTime::UNIX_EPOCH + Duration::from_millis(1_000_000 + ms);
        let mut spotting = Spotting { others: Others::SpottedNear, ..Spotting::default() };
        spotting.open(at(0));
        assert_eq!(spotting.admits(at(300)), Admit::Judge, "a far car's, say");
        assert_eq!(spotting.admits(at(5_000)), Admit::Judge, "still that spotting's");
        spotting.near(at(5_000));
        assert_eq!(spotting.admits(at(5_100)), Admit::Play, "the near car's other sounds");
        assert_eq!(spotting.admits(at(7_000)), Admit::No, "its whoop over");
    }
}
