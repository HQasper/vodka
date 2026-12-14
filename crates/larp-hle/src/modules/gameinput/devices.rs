//! Which kind of pad is in each host slot, as its source last said, and the
//! real device behind each of Steam Input's emulated pads; and the kind of
//! device a pad's family is for the prompts that follow the last device
//! used ([`super::LastInput`]): the Steam Controller (2026) and the Steam
//! Deck, which names its buttons the same way, show their L1/R1/L2/R2/L3/R3
//! names.

use std::sync::atomic::{AtomicU8, Ordering};

use larp_core::steampad::Family;

use super::{LastInput, PADS};

const NONE: u8 = 0xFF;

const fn encode(family: Option<Family>) -> u8 {
    match family {
        None => NONE,
        Some(Family::Xbox) => 0,
        Some(Family::PlayStation) => 1,
        Some(Family::SteamController2026) => 2,
        Some(Family::SteamController2015) => 3,
        Some(Family::SteamDeck) => 4,
        Some(Family::Other) => 5,
    }
}

const fn decode(code: u8) -> Option<Family> {
    match code {
        0 => Some(Family::Xbox),
        1 => Some(Family::PlayStation),
        2 => Some(Family::SteamController2026),
        3 => Some(Family::SteamController2015),
        4 => Some(Family::SteamDeck),
        5 => Some(Family::Other),
        _ => None,
    }
}

/// Per host slot, the family of the pad there, as its source last said.
static SLOT_FAMILY: [AtomicU8; PADS] = [const { AtomicU8::new(NONE) }; PADS];

/// Says what kind of pad is in `slot` (`None`: none).
pub(super) fn set_family(slot: usize, family: Option<Family>) {
    if let Some(at) = SLOT_FAMILY.get(slot) {
        let code = encode(family);
        if at.swap(code, Ordering::Relaxed) != code && family.is_some() {
            tracing::info!(slot, family = family.map_or("none", Family::name), "input: pad kind in slot");
        }
    }
}

/// The kind of pad in `slot`.
fn family(slot: usize) -> Option<Family> {
    SLOT_FAMILY.get(slot).and_then(|at| decode(at.load(Ordering::Relaxed)))
}

/// What the presses of the pad in `slot` count as for the prompts (a pad
/// whose kind is not known: an Xbox pad's).
pub(super) fn slot_input(slot: usize) -> LastInput {
    family(slot).map_or(LastInput::Pad, input_of)
}

/// Per host slot, the real device behind Steam Input's virtual pad there
/// (`super::steaminput`), as last asked.
static VIRTUAL_FAMILY: [AtomicU8; PADS] = [const { AtomicU8::new(NONE) }; PADS];

/// Records the real devices behind Steam Input's virtual pads.
pub(super) fn set_virtual(families: [Option<Family>; PADS]) {
    for (at, family) in VIRTUAL_FAMILY.iter().zip(families) {
        at.store(encode(family), Ordering::Relaxed);
    }
}

/// The real device behind Steam Input's virtual pad in `slot`, if one is there.
pub(super) fn virtual_family(slot: usize) -> Option<Family> {
    VIRTUAL_FAMILY.get(slot).and_then(|at| decode(at.load(Ordering::Relaxed)))
}

/// The kind of device `family`'s presses count as, for the prompts.
pub(super) const fn input_of(family: Family) -> LastInput {
    match family {
        Family::SteamController2026 | Family::SteamDeck => LastInput::SteamPad,
        // The 2015 controller's are LB/RB/LT/RT, as an Xbox pad's; a
        // PlayStation pad behind Steam Input is read as an Xbox pad.
        Family::Xbox | Family::SteamController2015 | Family::PlayStation | Family::Other => {
            LastInput::Pad
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_family_counts_as_its_own_kind_of_device() {
        assert_eq!(input_of(Family::SteamController2026), LastInput::SteamPad);
        assert_eq!(input_of(Family::SteamDeck), LastInput::SteamPad);
        assert_eq!(input_of(Family::Xbox), LastInput::Pad);
        assert_eq!(input_of(Family::SteamController2015), LastInput::Pad);
    }

    #[test]
    fn a_slot_keeps_the_family_its_source_names() {
        set_family(3, Some(Family::SteamController2026));
        assert_eq!(family(3), Some(Family::SteamController2026));
        set_family(3, None);
        assert_eq!(family(3), None);
        for family in [
            Family::Xbox,
            Family::PlayStation,
            Family::SteamController2026,
            Family::SteamController2015,
            Family::SteamDeck,
            Family::Other,
        ] {
            assert_eq!(decode(encode(Some(family))), Some(family));
        }
        assert_eq!(decode(encode(None)), None);
    }
}
