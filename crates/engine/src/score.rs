//! Search values and their public representation.

use crate::nnue::SCALE;
use std::cmp::Ordering;
use std::fmt;

/// Deepest distance from the root that can be searched.
pub const MAX_PLY: usize = 240;

pub const INFINITE: i32 = 32_001;
pub const MATE: i32 = 32_000;
/// Scores beyond this are "mate in n".
pub const MATE_BOUND: i32 = MATE - MAX_PLY as i32 - 1;
/// Static evaluations stay clearly below any mate score.
pub const EVAL_LIMIT: i32 = MATE_BOUND - 1;
/// Marks a missing value in the hash table and search stack.
pub const NONE: i32 = 32_002;
pub const DRAW: i32 = 0;

#[inline(always)]
pub const fn mated_in(ply: usize) -> i32 {
    -MATE + ply as i32
}

#[inline(always)]
pub const fn mate_in(ply: usize) -> i32 {
    MATE - ply as i32
}

#[inline(always)]
pub const fn is_mate(score: i32) -> bool {
    score.abs() >= MATE_BOUND
}

/// An evaluation from the point of view of the side to move.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Score {
    /// Centipawns.
    Cp(i32),
    /// Moves until mate; negative when the side to move gets mated, and zero
    /// when it already is.
    Mate(i32),
}

impl Score {
    pub(crate) fn from_internal(value: i32) -> Score {
        if value >= MATE_BOUND {
            Score::Mate((MATE - value + 1) / 2)
        } else if value <= -MATE_BOUND {
            Score::Mate(-(MATE + value) / 2)
        } else if value.abs() <= 1 {
            // The search lets draw scores vary by one, see `draw_score`.
            Score::Cp(0)
        } else {
            Score::Cp(value)
        }
    }

    /// The share of the point this side can expect, from 0 for a certain loss
    /// to 1 for a certain win.
    pub fn expected_points(self) -> f64 {
        match self {
            Score::Cp(cp) => 1.0 / (1.0 + (-f64::from(cp) / f64::from(SCALE)).exp()),
            Score::Mate(n) => f64::from(n > 0),
        }
    }

    /// The same evaluation seen from the other side.
    pub fn flipped(self) -> Score {
        match self {
            Score::Cp(cp) => Score::Cp(-cp),
            Score::Mate(n) => Score::Mate(-n),
        }
    }
}

/// From the worst to the best.
impl Ord for Score {
    fn cmp(&self, other: &Score) -> Ordering {
        // Mate as soon as possible, or being mated as late as possible.
        let rank = |score: &Score| match *score {
            Score::Mate(n) if n > 0 => (1, -n),
            Score::Cp(cp) => (0, cp),
            Score::Mate(n) => (-1, -n),
        };
        rank(self).cmp(&rank(other))
    }
}

impl PartialOrd for Score {
    fn partial_cmp(&self, other: &Score) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// UCI notation, e.g. `cp 34` or `mate -3`.
impl fmt::Display for Score {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Score::Cp(cp) => write!(f, "cp {cp}"),
            Score::Mate(n) => write!(f, "mate {n}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mate_distances_count_moves() {
        assert_eq!(Score::from_internal(mate_in(1)), Score::Mate(1));
        assert_eq!(Score::from_internal(mate_in(3)), Score::Mate(2));
        assert_eq!(Score::from_internal(mated_in(2)), Score::Mate(-1));
        assert_eq!(Score::from_internal(mated_in(4)), Score::Mate(-2));
        assert_eq!(Score::from_internal(-150), Score::Cp(-150));
        assert_eq!(Score::from_internal(-1), Score::Cp(0));
        assert_eq!(Score::Mate(2).flipped(), Score::Mate(-2));
    }

    #[test]
    fn scores_have_an_order() {
        use Score::{Cp, Mate};
        let scores = [Mate(0), Mate(-1), Mate(-7), Cp(-900), Cp(0), Cp(12), Mate(7), Mate(1)];
        assert!(scores.is_sorted());
        // The internal values have the same one.
        let values = [mated_in(0), mated_in(2), -EVAL_LIMIT, 0, EVAL_LIMIT, mate_in(3), mate_in(1)];
        assert!(values.is_sorted() && values.map(Score::from_internal).is_sorted());
    }
}
