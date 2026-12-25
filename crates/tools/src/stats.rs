//! Match statistics.
//!
//! Games are played in pairs with the same opening and swapped colours. The
//! two results of a pair are not independent (an opening may favour one side),
//! so all statistics are based on pairs rather than on single games.

/// Number of pairs by the points they brought: 0, ½, 1, 1½ or 2.
#[derive(Clone, Copy, Default, Debug)]
pub struct Tally {
    pub pairs: [u64; 5],
    pub wins: u64,
    pub draws: u64,
    pub losses: u64,
}

/// Elo difference that corresponds to an expected score.
pub fn elo_from_score(score: f64) -> f64 {
    let score = score.clamp(1e-6, 1.0 - 1e-6);
    -400.0 * (1.0 / score - 1.0).log10()
}

pub fn score_from_elo(elo: f64) -> f64 {
    1.0 / (1.0 + 10f64.powf(-elo / 400.0))
}

impl Tally {
    /// Adds a pair with the points scored in each game, in half points.
    pub fn add(&mut self, first: u32, second: u32) {
        self.pairs[(first + second) as usize] += 1;
        for points in [first, second] {
            match points {
                0 => self.losses += 1,
                1 => self.draws += 1,
                _ => self.wins += 1,
            }
        }
    }

    /// Adds a pair of which only the sum of the half points is known.
    pub fn add_points(&mut self, points: u32) {
        self.pairs[points as usize] += 1;
    }

    pub fn games(&self) -> u64 {
        self.wins + self.draws + self.losses
    }

    /// Mean and variance of the score per pair, scaled to `0..=1`.
    fn moments(&self) -> (f64, f64, f64) {
        let n: u64 = self.pairs.iter().sum();
        // A tiny prior avoids zero variance when there are few results.
        let count = |i: usize| self.pairs[i] as f64 + 1e-3;
        let total: f64 = (0..5).map(count).sum();
        let mean = (0..5).map(|i| count(i) * i as f64 / 4.0).sum::<f64>() / total;
        let variance =
            (0..5).map(|i| count(i) * (i as f64 / 4.0 - mean).powi(2)).sum::<f64>() / total;
        (n as f64, mean, variance)
    }

    /// Elo difference and its 95% error margin.
    pub fn elo(&self) -> (f64, f64) {
        let (n, mean, variance) = self.moments();
        if n == 0.0 {
            return (0.0, f64::INFINITY);
        }
        let margin = 1.96 * (variance / n).sqrt();
        let (low, high) = (elo_from_score(mean - margin), elo_from_score(mean + margin));
        (elo_from_score(mean), (high - low) / 2.0)
    }

    /// Log-likelihood ratio of "the difference is `elo1`" against "it is
    /// `elo0`", for a sequential probability ratio test.
    pub fn llr(&self, elo0: f64, elo1: f64) -> f64 {
        let (n, mean, variance) = self.moments();
        let (s0, s1) = (score_from_elo(elo0), score_from_elo(elo1));
        n * (s1 - s0) * (2.0 * mean - s0 - s1) / (2.0 * variance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elo_and_score_are_inverse() {
        for elo in [-300.0, -10.0, 0.0, 5.0, 250.0] {
            assert!((elo_from_score(score_from_elo(elo)) - elo).abs() < 1e-6);
        }
        assert!((score_from_elo(400.0) - 10.0 / 11.0).abs() < 1e-9);
    }

    #[test]
    fn likelihood_ratio_points_in_the_right_direction() {
        let mut better = Tally::default();
        let mut equal = Tally::default();
        for i in 0..1000 {
            better.add(if i % 5 == 0 { 2 } else { 1 }, 1);
            equal.add(
                1,
                if i % 10 == 0 {
                    2
                } else if i % 10 == 1 {
                    0
                } else {
                    1
                },
            );
        }
        assert!(better.llr(0.0, 5.0) > 3.0);
        assert!(equal.llr(0.0, 5.0) < better.llr(0.0, 5.0));
        let (elo, margin) = better.elo();
        assert!(elo > 30.0 && margin < 10.0, "{elo} {margin}");
        assert!(equal.elo().0.abs() < 1.0);
    }
}
