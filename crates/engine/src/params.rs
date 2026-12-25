//! Numeric search parameters.
//!
//! In normal builds these are plain constants. With the `tune` feature they can
//! be changed at run time through UCI options, which is how the values were
//! found: by playing many fast games with slightly different settings.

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
    weight_main = 1024, 256..=2048;
    weight_pawn = 1024, 0..=2048;
    weight_reply = 1024, 256..=2048;
    weight_follow_up = 1024, 256..=2048;
    weight_plan = 512, 0..=2048;
    /// Captures are ranked by the captured piece and by their history.
    order_victim = 16, 4..=40;
    /// How much a capture with a good rank may lose and still be tried early.
    order_slack = 16, 0..=64;
    /// Bonus for quiet moves that give check safely.
    order_check = 9000, 0..=20000;
    /// Per value unit of a piece leaving a square attacked by a lesser piece.
    order_escape = 1100, 0..=3000;
    /// Per value unit of a piece entering such a square.
    order_danger = 1100, 0..=3000;

    /// Reverse futility: how far above beta the evaluation has to be per depth.
    rfp_margin = 78, 30..=150;
    rfp_improving = 70, 0..=150;
    razor_base = 260, 100..=600;
    razor_slope = 230, 50..=500;

    /// Depth reduction after a null move, in 1024ths of a ply.
    null_base = 4096, 2048..=6144;
    null_slope = 342, 100..=600;
    null_eval_divisor = 200, 80..=400;
    null_margin = 170, 0..=400;
    null_depth_slope = 20, 0..=40;

    probcut_margin = 190, 80..=350;
    probcut_improving = 50, 0..=120;

    table_cut_margin = 400, 150..=700;

    /// Late move reductions, in 1024ths of a ply.
    lmr_base = 800, 0..=2000;
    lmr_divisor = 2304, 1500..=4000;
    lmr_non_pv = 700, 0..=2500;
    lmr_cut_node = 1700, 0..=3500;
    lmr_not_improving = 700, 0..=2000;
    lmr_was_pv = 1200, 0..=2500;
    lmr_noisy_table_move = 900, 0..=2500;
    lmr_child_cutoffs = 900, 0..=2500;
    lmr_check = 900, 0..=2500;
    lmr_history = 9000, 3000..=20000;
    lmr_noisy_history = 9000, 3000..=20000;
    lmr_uncertain = 6, 0..=40;
    /// How much better than expected a move must be to be searched even deeper.
    lmr_deeper = 40, 5..=120;

    /// Number of moves after which quiet ones are skipped, in 16ths.
    lmp_base = 64, 16..=160;
    lmp_slope = 16, 6..=40;

    futility_base = 110, 20..=300;
    futility_slope = 95, 30..=200;
    history_pruning = 3300, 1000..=8000;
    see_quiet = 24, 5..=80;
    see_noisy = 95, 30..=200;

    singular_margin = 16, 4..=48;
    double_margin = 18, 0..=60;
    triple_margin = 90, 30..=250;

    history_bonus_slope = 170, 50..=400;
    history_bonus_offset = 80, 0..=400;
    history_bonus_max = 1700, 600..=4000;
    history_malus_slope = 170, 50..=400;
    history_malus_offset = 80, 0..=400;
    history_malus_max = 1500, 600..=4000;

    /// Reward for a quiet move that left the opponent without a good answer.
    refuter_bonus = 700, 0..=2500;
    eval_bonus = 90, 0..=300;
    eval_bonus_max = 700, 0..=2500;
    hindsight_margin = 180, 40..=400;

    /// Weights of what the search has learned about the evaluation's errors, in
    /// 1024ths: by pawns, minor pieces, other pieces and the last two moves.
    correct_pawns = 512, 0..=1536;
    correct_minors = 512, 0..=1536;
    correct_pieces = 512, 0..=1536;
    correct_moves = 512, 0..=1536;

    qs_futility = 180, 50..=400;
    aspiration = 14, 5..=50;

    // EXPERIMENTS: all of them are off at their default values.
    x_low_ply = 0, 0..=4096;
    x_root_order = 0, 0..=1;
    x_plan6 = 0, 0..=2048;
    x_lmr_window = 0, 0..=3000;
    x_cut_agree = 0, 0..=1;
    x_aspiration_scale = 0, 0..=100;
    x_qs_moves = 64, 1..=64;
    x_qs_see = 0, 0..=100;
    x_early_malus = 0, 0..=2048;
    x_refuter_cont = 0, 0..=2048;
    x_rfp_uncertain = 0, 0..=64;
    x_lmr_bad_noisy = 0, 0..=2000;
    x_big_bonus = 0, 0..=2;
    x_learn_exact = 0, 0..=1;
    x_singular_depth = 7, 4..=10;
    x_iir_depth = 4, 2..=8;
    x_probcut_depth = 5, 3..=8;
    x_rfp_depth = 9, 6..=16;
}
