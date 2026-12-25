//! Deciding how long to think.

use std::time::Duration;

/// The state of a chess clock for the side to move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Clock {
    pub remaining: Duration,
    pub increment: Duration,
    /// Moves until the next time control, if there is one.
    pub moves_to_go: Option<u32>,
}

/// How long to think about one move.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// Do not begin another iteration after about this long. Scaled up and down
    /// depending on how clear the position is.
    pub soft: Option<Duration>,
    /// Abort the search at this point no matter what.
    pub hard: Option<Duration>,
}

impl Budget {
    pub const UNLIMITED: Budget = Budget { soft: None, hard: None };

    /// Exactly this much time.
    pub fn fixed(time: Duration, overhead: Duration) -> Budget {
        let time = time.saturating_sub(overhead).max(Duration::from_millis(1));
        Budget { soft: None, hard: Some(time) }
    }

    /// Until it is clear which move is best, but never longer than `longest`.
    /// Simple positions take about a tenth of that.
    pub fn until_clear(longest: Duration) -> Budget {
        Budget { soft: Some(longest / 6), hard: Some(longest) }
    }

    pub fn from_clock(clock: &Clock, overhead: Duration) -> Budget {
        let remaining =
            clock.remaining.saturating_sub(overhead).max(Duration::from_millis(1)).as_secs_f64();
        let increment = clock.increment.as_secs_f64();
        let (soft, hard) = match clock.moves_to_go {
            Some(moves) => {
                let moves = moves.clamp(1, 40) as f64;
                let share = remaining / moves;
                let limit = if moves <= 1.0 { 0.85 } else { 0.6 };
                (share * 0.9 + increment * 0.7, (share * 4.0 + increment).min(remaining * limit))
            }
            None => {
                let share = remaining * 0.042 + increment * 0.75;
                (share, (share * 4.5).min(remaining * 0.55))
            }
        };
        let hard = hard.max(0.001);
        Budget {
            soft: Some(Duration::from_secs_f64(soft.min(hard))),
            hard: Some(Duration::from_secs_f64(hard)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_plans_to_use_more_time_than_there_is() {
        let ms = Duration::from_millis;
        for remaining in [0, 1, 5, 20, 100, 1000, 60_000, 3_600_000] {
            for increment in [0, 10, 1000, 30_000] {
                for moves_to_go in [None, Some(0), Some(1), Some(2), Some(40), Some(500)] {
                    let clock =
                        Clock { remaining: ms(remaining), increment: ms(increment), moves_to_go };
                    let budget = Budget::from_clock(&clock, ms(10));
                    let hard = budget.hard.unwrap();
                    assert!(budget.soft.unwrap() <= hard);
                    assert!(
                        hard <= ms(remaining.saturating_sub(10)).max(ms(1)),
                        "{clock:?} {hard:?}"
                    );
                }
            }
        }
    }
}
