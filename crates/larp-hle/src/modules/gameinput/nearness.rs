//! How near a police car's whoop is, from how loud it is in the game's own
//! mix: a whoop is one sweeping tone, so the mix is followed along the
//! whoop's own frequency (as the game decoded it, `soundtap`) over its first
//! [`JUDGED`] samples. The owner, D23: the controller whooped for cars that
//! were far off or not heard at all; "you have to hear the whoop close up,
//! like max 10 meters". The game's per-sound volume is applied in its own
//! mixer, after the decoder larp provides, so the mix is where it shows.
//!
//! Test D22's and D23's recordings of the game's mix, the whoops' times from
//! `sounds.csv`, over their first 0.08 s: whoops heard close up came at
//! -17 to -29.5 dB ([`Heard::level`]), 4.6 to 17 dB over the moment before
//! ([`Heard::rise`]); those far off or not heard at -32.7 to -41 dB, -4.5 to
//! 2.9 dB over it.

/// Samples a frame, frames apart (48 kHz: 21 ms frames, 5.3 ms apart).
const N: usize = 1024;
const H: usize = 256;
/// The moment before: frames from this many before the whoop's start, every
/// [`BACK_STEP`]th (0.4 s).
const BACK: usize = 75;
const BACK_STEP: usize = 5;
/// The whoop is looked for this many frames either side of where it was
/// decoded (32 ms): the mix and the decoder are not quite in step.
const LAGS: usize = 6;
/// The whoop's samples judged: its first 0.08 s at 48 kHz.
pub(super) const JUDGED: usize = 3840;
/// The mix's samples needed before the whoop's start.
pub(super) const BEFORE: usize = (BACK + LAGS) * H;
/// A whoop's frames counted: those within 25 dB of its loudest.
const KEPT_DB: f32 = 25.0;
/// Its frequency followed within 5 % either way (the car's motion).
const SPREAD: f32 = 0.05;
/// A whoop near enough rises this far over the moment before, dB (test D22
/// and D23: 4.6 or more near, 2.9 or less far off).
pub(super) const RISE: f32 = 4.0;

/// A whoop as the mix has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Heard {
    /// Its level along its own frequency, dB.
    pub(super) level: f32,
    /// And that over the same frequencies in the moment before, dB.
    pub(super) rise: f32,
}

/// Frames of `len` samples (at least one).
fn frames(len: usize) -> usize {
    if len <= N { 1 } else { (len - N) / H + 1 }
}

/// The mix's samples needed from the start of a whoop of `len` samples.
pub(super) fn after(len: usize) -> usize {
    (frames(len.min(JUDGED)) - 1 + LAGS) * H + N
}

/// The whoop `whoop` (one channel, 48 kHz, from its start) in `mix` (one
/// channel, 48 kHz, from [`BEFORE`] samples before the whoop's start to
/// [`after`] samples after it); none if either is too short or the whoop is
/// silent.
pub(super) fn measure(whoop: &[f32], mix: &[f32]) -> Option<Heard> {
    let whoop = &whoop[..whoop.len().min(JUDGED)];
    if whoop.is_empty() || mix.len() < BEFORE + after(whoop.len()) {
        return None;
    }
    // The whoop's frequency (its loudest bin) in each frame loud enough.
    let mut track = Vec::new();
    for k in 0..frames(whoop.len()) {
        let power = spectrum(&whoop[k * H..whoop.len().min(k * H + N)]);
        let loudest = |a: (usize, f32), b: (usize, f32)| if b.1 > a.1 { b } else { a };
        let (bin, energy) = (1..N / 2).map(|bin| (bin, power[bin])).fold((0, 0.0), loudest);
        track.push((k, bin, energy));
    }
    let loudest = track.iter().fold(0.0f32, |a, t| a.max(t.2));
    if loudest <= 0.0 {
        return None;
    }
    let floor = loudest * 10f32.powf(-KEPT_DB / 10.0);
    let track: Vec<(usize, usize, usize)> = track
        .into_iter()
        .filter(|t| t.2 >= floor)
        .map(|(k, bin, _)| {
            let low = (bin as f32 * (1.0 - SPREAD)) as usize;
            let high = ((bin as f32 * (1.0 + SPREAD)).ceil() as usize + 1).min(N / 2 + 1);
            (k, low, high)
        })
        .collect();
    let span = track.last().map_or(1, |t| t.0 + 1);
    let mut spectra: Vec<Option<Vec<f32>>> = vec![None; BACK + 2 * LAGS + span + 1];
    let mut band = |frame: usize, low: usize, high: usize| -> f32 {
        let power = spectra[frame].get_or_insert_with(|| spectrum(&mix[frame * H..frame * H + N]));
        power[low..high].iter().sum()
    };
    let mut best: Option<Heard> = None;
    for lag in 0..=2 * LAGS {
        // The whoop's frames from mix frame `at`, and the moment before.
        let at = BACK + lag;
        let mut along = |from: usize| -> f32 {
            let sum: f32 = track.iter().map(|&(k, low, high)| band(from + k, low, high)).sum();
            sum / track.len() as f32
        };
        let now = along(at);
        let steps = BACK / BACK_STEP;
        let before: f32 = (0..steps).map(|i| along(at - BACK + i * BACK_STEP)).sum();
        let before = before / steps as f32;
        let heard = Heard {
            level: 10.0 * (now / N as f32 + 1e-15).log10(),
            rise: 10.0 * (now / (before + 1e-15)).log10(),
        };
        if best.is_none_or(|best| heard.level > best.level) {
            best = Some(heard);
        }
    }
    best
}

/// The power of each frequency of `samples` (up to [`N`], zero after),
/// windowed (Hann), bins 0 to N / 2.
fn spectrum(samples: &[f32]) -> Vec<f32> {
    let mut re = [0.0f32; N];
    let mut im = [0.0f32; N];
    for (i, &sample) in samples.iter().take(N).enumerate() {
        let window = 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (N - 1) as f32).cos();
        re[i] = sample * window;
    }
    fft(&mut re, &mut im);
    (0..=N / 2).map(|bin| re[bin] * re[bin] + im[bin] * im[bin]).collect()
}

/// An in-place radix-2 transform of [`N`] points (unscaled).
fn fft(re: &mut [f32; N], im: &mut [f32; N]) {
    let bits = N.trailing_zeros();
    for i in 0..N {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= N {
        let step = -std::f32::consts::TAU / size as f32;
        for start in (0..N).step_by(size) {
            for k in 0..size / 2 {
                let (sin, cos) = (step * k as f32).sin_cos();
                let (a, b) = (start + k, start + k + size / 2);
                let (tr, ti) = (re[b] * cos - im[b] * sin, re[b] * sin + im[b] * cos);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        size *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A whoop as the bank has them: a rising sweep, 800 to 1,250 Hz.
    fn sweep(len: usize, amplitude: f32) -> Vec<f32> {
        let mut phase = 0.0f32;
        (0..len)
            .map(|i| {
                let hz = 800.0 + 450.0 * i as f32 / len as f32;
                phase += std::f32::consts::TAU * hz / 48_000.0;
                amplitude * phase.sin()
            })
            .collect()
    }

    /// The game's mix around it: noise (-37 dB, as the game's mix was in
    /// test D23), and the whoop at `level`, `late` samples after it was
    /// decoded.
    fn mix(whoop: &[f32], level: f32, late: usize) -> Vec<f32> {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let len = BEFORE + after(whoop.len()) + late;
        let mut mix: Vec<f32> = (0..len)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                0.05 * ((seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5)
            })
            .collect();
        for (i, sample) in whoop.iter().enumerate() {
            if let Some(slot) = mix.get_mut(BEFORE + late + i) {
                *slot += sample * level;
            }
        }
        mix
    }

    #[test]
    fn the_transform_finds_a_tone_in_its_bin() {
        let tone: Vec<f32> =
            (0..N).map(|i| (std::f32::consts::TAU * 47.0 * i as f32 / N as f32).sin()).collect();
        let power = spectrum(&tone);
        let loudest = (0..=N / 2).max_by(|&a, &b| power[a].total_cmp(&power[b]));
        assert_eq!(loudest, Some(47));
    }

    #[test]
    fn a_whoop_close_by_is_loud_along_its_frequency_and_one_far_off_is_not() {
        let whoop = sweep(9_600, 0.5);
        let near = measure(&whoop, &mix(&whoop, 0.05, 0)).expect("measured");
        let far = measure(&whoop, &mix(&whoop, 0.002, 0)).expect("measured");
        assert!(near.level > far.level + 20.0, "{near:?} {far:?}");
        assert!(near.rise > 10.0 && far.rise < 4.0, "{near:?} {far:?}");
        let late = measure(&whoop, &mix(&whoop, 0.05, 1_000)).expect("measured");
        assert!((late.level - near.level).abs() < 3.0, "found 21 ms late: {late:?}");
        let short = &whoop[..2_000];
        assert!(measure(short, &mix(short, 0.05, 0)).is_some_and(|h| h.rise > 10.0), "a chirp");
        assert_eq!(measure(&whoop, &[0.0; 100]), None, "not enough of the mix");
        assert_eq!(measure(&[0.0; 4_000], &mix(&whoop, 0.05, 0)), None, "silence");
    }
}
