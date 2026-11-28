// transposition table: a shared, lockless hash of previously searched positions.
use crate::chess::moves::Move;
use crate::engine::params::sp;
use crate::engine::search::MATE_THRESHOLD;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

// what a stored score means relative to the true score of the position.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bound {
    Exact, // searched inside the window - the true score
    Lower, // failed high (beta cutoff) - true score >= stored score
    Upper, // failed low (never beat alpha) - true score <= stored score
}

#[derive(Clone, Copy, Debug)]
pub struct TTEntry {
    pub score: i16, // ply-independent - convert with score_from_tt before use
    pub depth: u8,
    pub bound: Bound,
    pub best_move: Move,
    pub age: u8, // move number the entry was written at - stale entries get replaced first
}

impl TTEntry {
    // packed layout (msb->lsb): score:16, depth:6, bound:2, best_move:16, age:8.
    fn pack(&self) -> u64 {
        let bound_bits: u64 = match self.bound {
            Bound::Exact => 0,
            Bound::Lower => 1,
            Bound::Upper => 2,
        };
        ((self.score as u16 as u64) << 32)
            | ((self.depth as u64) << 26)
            | (bound_bits << 24)
            | ((self.best_move.bits() as u64) << 8)
            | self.age as u64
    }

    fn unpack(data: u64) -> Self {
        let bound = match (data >> 24) & 0x3 {
            0 => Bound::Exact,
            1 => Bound::Lower,
            2 => Bound::Upper,
            _ => unreachable!("only bounds 0-2 are ever packed"),
        };
        Self {
            score: (data >> 32) as i16,
            depth: ((data >> 26) as u8) & 0x3F,
            bound,
            best_move: Move::from_bits((data >> 8) as u16),
            age: data as u8,
        }
    }

    // higher is more worth keeping: depth, penalized per move of staleness.
    fn relevance(&self, current_age: u8) -> i16 {
        self.depth as i16 - (current_age.wrapping_sub(self.age) as i16) * sp().tt_age_factor
    }
}

// key_xor_data holds zobrist_key ^ data rather than the raw key. two separate atomics can be read
// mid-write by another thread (half old, half new) - the xor then reconstructs a bogus key, so the
// torn read is rejected as a miss instead of trusted. the full key (not a truncated tag) avoids
// false hits between different positions.
struct TTSlot {
    key_xor_data: AtomicU64,
    data: AtomicU64,
}

// cloning shares the same slots (Arc) - that's how threads share one table.
#[derive(Clone)]
pub struct TT {
    slots: Arc<Vec<TTSlot>>,
}

impl TT {
    pub fn new(size_mb: usize) -> Self {
        let slot_count = size_mb * (1 << 20) / size_of::<TTSlot>();
        let slots = std::iter::repeat_with(|| TTSlot {
            key_xor_data: AtomicU64::new(0),
            data: AtomicU64::new(0),
        })
        .take(slot_count)
        .collect();
        Self {
            slots: Arc::new(slots),
        }
    }

    // zeroes every slot in place, visible to all clones immediately.
    pub fn clear(&self) {
        for slot in self.slots.iter() {
            slot.key_xor_data.store(0, Ordering::Relaxed);
            slot.data.store(0, Ordering::Relaxed);
        }
    }

    fn slot(&self, zobrist_key: u64) -> &TTSlot {
        &self.slots[(zobrist_key % self.slots.len() as u64) as usize]
    }

    // the entry for this exact position, or None on a miss (empty, other position, or torn read).
    pub fn probe(&self, zobrist_key: u64) -> Option<TTEntry> {
        let slot = self.slot(zobrist_key);
        let key_xor_data = slot.key_xor_data.load(Ordering::Relaxed);
        let data = slot.data.load(Ordering::Relaxed);
        if key_xor_data ^ data == zobrist_key {
            Some(TTEntry::unpack(data))
        } else {
            None
        }
    }

    // replaces the slot's entry if ours is more relevant - or equally relevant, but exact where
    // the existing one is only a bound.
    pub fn store(&self, zobrist_key: u64, entry: TTEntry) {
        let slot = self.slot(zobrist_key);
        let existing = TTEntry::unpack(slot.data.load(Ordering::Relaxed));
        let existing_relevance = existing.relevance(entry.age);
        let our_relevance = entry.depth as i16;

        let replace = if existing_relevance == our_relevance {
            entry.bound == Bound::Exact && existing.bound != Bound::Exact
        } else {
            existing_relevance < our_relevance
        };
        if replace {
            let data = entry.pack();
            slot.key_xor_data
                .store(zobrist_key ^ data, Ordering::Relaxed);
            slot.data.store(data, Ordering::Relaxed);
        }
    }
}

// mate scores are stored relative to the stored node, not the root, so one entry stays valid
// when the position is reached at a different ply.
pub fn score_to_tt(score: i16, ply: u8) -> i16 {
    if score > MATE_THRESHOLD {
        score + ply as i16
    } else if score < -MATE_THRESHOLD {
        score - ply as i16
    } else {
        score
    }
}

pub fn score_from_tt(score: i16, ply: u8) -> i16 {
    if score > MATE_THRESHOLD {
        score - ply as i16
    } else if score < -MATE_THRESHOLD {
        score + ply as i16
    } else {
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn clone_shares_the_same_underlying_slots() {
        let tt = TT::new(1);
        let tt_a = tt.clone();
        let tt_b = tt.clone();

        assert!(
            Arc::ptr_eq(&tt_a.slots, &tt_b.slots),
            "clones point at different allocations - TT is NOT sharing slots"
        );

        let idx = 5usize;
        thread::spawn(move || {
            tt_a.slots[idx].data.store(123456789, Ordering::Relaxed);
        })
        .join()
        .unwrap();

        let seen = tt_b.slots[idx].data.load(Ordering::Relaxed);
        assert_eq!(
            seen, 123456789,
            "write through tt_a's clone was not visible through tt_b's clone"
        );
    }

    #[test]
    fn pack_unpack_round_trips() {
        let entry = TTEntry {
            score: -9123,
            depth: 37,
            bound: Bound::Upper,
            best_move: Move::from_bits(0xBEEF),
            age: 201,
        };
        let back = TTEntry::unpack(entry.pack());
        assert_eq!(back.score, entry.score);
        assert_eq!(back.depth, entry.depth);
        assert_eq!(back.bound, entry.bound);
        assert_eq!(back.best_move, entry.best_move);
        assert_eq!(back.age, entry.age);
    }
}
