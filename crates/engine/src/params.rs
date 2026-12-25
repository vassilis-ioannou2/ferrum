//! Numeric search parameters.
//!
//! In normal builds these are plain constants. With the `tune` feature they can be changed
//! at run time through UCI options. That is how the values were found: `ferrum-tools tune`
//! played 50,000 fast games with slightly different settings. `ferrum-tools screen` then
//! measured in 3,600 longer games how much of these changes to keep.

/// A parameter with its default value and sensible range.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub value: i32,
    pub min: i32,
    pub max: i32,
}

macro_rules! params {
    ($($(#[$doc:meta])* $name:ident = $value:literal, $min:literal..=$max:literal;)*) => {
        pub const ALL: &[Param] = &[
            $(Param { name: stringify!($name), value: $value, min: $min, max: $max },)*
        ];

        #[cfg(not(feature = "tune"))]
        mod access {
            $($(#[$doc])* #[inline(always)] pub const fn $name() -> i32 { $value })*
        }

        #[cfg(feature = "tune")]
        mod access {
            use std::sync::atomic::{AtomicI32, Ordering::Relaxed};
            #[allow(non_upper_case_globals)]
            mod cells {
                use super::AtomicI32;
                $(pub static $name: AtomicI32 = AtomicI32::new($value);)*
            }
            $($(#[$doc])* #[inline(always)] pub fn $name() -> i32 { cells::$name.load(Relaxed) })*

            /// Changes a parameter. Returns false if there is none of that name.
            pub fn set(name: &str, value: i32) -> bool {
                match name {
                    $(stringify!($name) => cells::$name.store(value, Relaxed),)*
                    _ => return false,
                }
                true
            }
        }
        pub use access::*;
    };
}

params! {
    /// Weights of the statistics that rank quiet moves, in 1024ths: the move by
    /// itself, with this pawn structure, and after the moves one, two and four
    /// plies ago.
    weight_main = 1112, 256..=2048;
    weight_pawn = 556, 0..=2048;
    weight_reply = 844, 256..=2048;
    weight_follow_up = 1117, 256..=2048;
    weight_plan = 527, 0..=2048;
    /// Captures are ranked by the captured piece and by their history.
    order_victim = 15, 4..=40;
    /// How much a capture with a good rank may lose and still be tried early.
    order_slack = 13, 0..=64;
    /// Bonus for quiet moves that give check safely.
    order_check = 10128, 0..=20000;
    /// Per value unit of a piece leaving a square attacked by a lesser piece.
    order_escape = 1234, 0..=3000;
    /// Per value unit of a piece entering such a square.
    order_danger = 955, 0..=3000;

    /// Reverse futility: how far above beta the evaluation has to be per depth.
    rfp_margin = 78, 30..=150;
    rfp_improving = 53, 0..=150;
    /// The same if the opponent's last move has made things worse for them.
    rfp_worsening = 4, -60..=60;

    /// Depth reduction after a null move, in 1024ths of a ply.
    null_base = 4266, 2048..=6144;
    null_slope = 316, 100..=600;
    null_eval_divisor = 175, 80..=400;
    null_margin = 135, 0..=400;
    null_depth_slope = 18, 0..=40;

    probcut_margin = 182, 80..=350;
    probcut_improving = 54, 0..=120;

    table_cut_margin = 435, 150..=700;

    /// Late move reductions, in 1024ths of a ply.
    lmr_base = 786, 0..=2000;
    lmr_divisor = 2240, 1500..=4000;
    lmr_non_pv = 741, 0..=2500;
    lmr_cut_node = 1721, 0..=3500;
    lmr_not_improving = 727, 0..=2000;
    lmr_noisy = 1048, 0..=2500;
    lmr_was_pv = 1221, 0..=2500;
    lmr_noisy_table_move = 911, 0..=2500;
    lmr_child_cutoffs = 917, 0..=2500;
    lmr_check = 926, 0..=2500;
    lmr_history = 8952, 3000..=20000;
    lmr_noisy_history = 8996, 3000..=20000;
    lmr_uncertain = 6, 0..=40;
    /// How much better than expected a move must be to be searched even deeper.
    lmr_deeper = 41, 5..=120;

    /// Number of moves after which quiet ones are skipped, in 16ths.
    lmp_base = 68, 16..=160;
    lmp_slope = 12, 6..=40;

    futility_base = 83, 20..=300;
    futility_slope = 80, 30..=200;
    history_pruning = 3654, 1000..=8000;
    see_quiet = 18, 5..=80;
    /// How much more a quiet move with a good history may lose.
    see_history = 50, 0..=200;
    see_noisy = 88, 30..=200;

    singular_margin = 19, 4..=48;
    double_margin = 19, 0..=60;
    triple_margin = 92, 30..=250;

    history_bonus_slope = 209, 50..=400;
    history_bonus_offset = 40, 0..=400;
    history_bonus_max = 1954, 600..=4000;
    history_malus_slope = 171, 50..=400;
    history_malus_offset = 38, 0..=400;
    history_malus_max = 1384, 600..=4000;
    /// How much smaller the penalty is for each quiet move that was tried before.
    malus_decay = 36, 0..=160;
    /// How much larger it is for the first one, which looked like the best move.
    malus_first = 382, 0..=1024;
    /// The penalty for captures compared to that for quiet moves, in 1024ths.
    malus_noisy = 1284, 256..=2500;
    /// What is left of the main history when a new search begins, in 1024ths.
    history_keep = 776, 0..=1024;

    /// The reward if the best move only improved the result without exceeding the limit.
    exact_bonus = 998, 0..=2048;
    /// Reward for a quiet move that left the opponent without a good answer.
    refuter_bonus = 888, 0..=2500;
    /// The same for its history as a reply to the moves before.
    refuter_reply_bonus = 1008, 0..=2500;
    /// And with the pawn structure.
    refuter_pawn_bonus = 867, 0..=2500;
    /// The change after a move has been searched a second time with more depth.
    research_bonus = 1084, 0..=2500;
    /// Penalty for a quiet move that was among the first ones and refuted at once.
    early_malus = 715, 0..=2048;
    eval_bonus = 122, 0..=300;
    eval_bonus_max = 836, 0..=2500;
    hindsight_margin = 190, 40..=400;

    /// Weights of what the search has learned about the evaluation's errors, in
    /// 1024ths: by pawns, minor pieces, other pieces, the last two moves, and the last one
    /// together with the one three plies before it.
    correct_pawns = 538, 0..=1536;
    correct_minors = 484, 0..=1536;
    correct_pieces = 636, 0..=1536;
    correct_moves = 526, 0..=1536;
    correct_plan = 453, 0..=1536;
    /// How fast it learns, in 1024ths.
    correct_speed = 3482, 512..=6144;

    qs_futility = 182, 50..=400;
    aspiration = 16, 5..=50;
}
