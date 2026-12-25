//! Checks that what the search claims is true.

use ferrum_core::{Color, Move, Position, START_FEN};
use ferrum_engine::{Clock, Engine, Limits, Score, SearchResult, uci::with_large_stack};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

fn pos(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen}: {e}"))
}

fn depth(depth: u32) -> Limits {
    Limits { depth: Some(depth), ..Limits::default() }
}

fn nodes(nodes: u64) -> Limits {
    Limits { nodes: Some(nodes), ..Limits::default() }
}

fn search(pos: &Position, history: &[u64], limits: &Limits) -> SearchResult {
    let (pos, history, limits) = (*pos, history.to_vec(), limits.clone());
    with_large_stack(move || {
        let never = AtomicBool::new(false);
        Engine::new(1, 16).search(&pos, &history, &limits, &never, &mut |_| {})
    })
}

/// Plays moves in standard notation and returns the final position with the
/// hashes of the ones before it.
fn play(fen: &str, moves: &str) -> (Position, Vec<u64>) {
    let mut now = pos(fen);
    let mut history = Vec::new();
    for san in moves.split_whitespace() {
        history.push(now.hash());
        now.play(now.parse_san(san).unwrap());
    }
    (now, history)
}

// ----- mates ---------------------------------------------------------------

/// Can the side to move force mate within `n` moves? Tries everything.
fn can_mate(pos: &Position, n: u32) -> bool {
    n > 0
        && pos.legal_moves().iter().any(|mv| {
            let next = pos.after(*mv);
            // Quiet last moves cannot be mate.
            (n > 1 || next.in_check()) && is_mated(&next, n - 1)
        })
}

/// Is the side to move mated within `n` moves whatever it does?
fn is_mated(pos: &Position, n: u32) -> bool {
    let moves = pos.legal_moves();
    if moves.is_empty() {
        return pos.in_check();
    }
    n > 0 && moves.iter().all(|mv| can_mate(&pos.after(*mv), n))
}

#[test]
fn finds_the_shortest_mate() {
    for (fen, n) in [
        ("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", 1),
        ("r1bqkb1r/pppp1ppp/2n2n2/4p2Q/2B1P3/8/PPPP1PPP/RNB1K1NR w KQkq - 4 4", 1),
        ("7k/8/8/8/8/8/8/KRR5 w - - 0 1", 2),
        ("2rr3k/pp3pp1/1nnqbN1p/3pN3/2pP4/2P3Q1/PPB4P/R4RK1 w - - 0 1", 2),
        ("r5rk/5p1p/5R2/4B3/8/8/7P/7K w - - 0 1", 3),
        // Only promoting to a knight is mate.
        ("8/5P1k/8/4B2K/8/8/8/6R1 w - - 0 1", 1),
        // Promoted queens everywhere.
        ("k7/8/8/2Q1QQ2/8/8/8/K7 w - - 0 1", 1),
    ] {
        let pos = pos(fen);
        assert!(can_mate(&pos, n) && !can_mate(&pos, n - 1), "{fen}: the test itself is wrong");
        let result = search(&pos, &[], &nodes(200_000));
        assert_eq!(result.lines[0].score, Score::Mate(n as i32), "{fen}");
        // The line has to lead to mate, too.
        let mut end = pos;
        for mv in &result.lines[0].pv {
            assert!(end.is_legal(*mv));
            end.play(*mv);
        }
        assert!(end.in_check() && end.legal_moves().is_empty(), "{fen}: {:?}", result.lines[0].pv);
    }
}

#[test]
fn sees_that_it_is_being_mated() {
    // Two rooks against a bare king that is to move.
    let result = search(&pos("8/8/8/8/8/2k5/r7/1r4K1 w - - 0 1"), &[], &depth(8));
    assert_eq!(result.best, None, "this is already mate");
    let result = search(&pos("8/8/8/8/8/1rk5/r7/6K1 w - - 0 1"), &[], &depth(8));
    assert_eq!(result.lines[0].score, Score::Mate(-1));
}

fn random(seed: &mut u64) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 8) as usize
}

/// Searches many random positions and checks every announced short mate by
/// trying all moves.
#[test]
fn announced_mates_are_real() {
    let mut seed = 0xBEEF_CAFE_1234_5678;
    let mut checked = 0;
    let result = with_large_stack(move || {
        let mut engine = Engine::new(1, 16);
        let never = AtomicBool::new(false);
        for _ in 0..3000 {
            // Random games quickly lead to exposed kings.
            let mut now = Position::start();
            for _ in 0..20 + random(&mut seed) % 60 {
                let moves = now.legal_moves();
                if moves.is_empty() {
                    break;
                }
                now.play(moves[random(&mut seed) % moves.len()]);
            }
            if now.outcome().is_some() {
                continue;
            }
            let result = engine.search(&now, &[], &depth(6), &never, &mut |_| {});
            match result.lines[0].score {
                Score::Mate(n @ 1..=2) => {
                    assert!(can_mate(&now, n as u32), "no mate in {n}: {}", now.fen());
                    assert!(is_mated(&now.after(result.best.unwrap()), n as u32 - 1));
                    checked += 1;
                }
                Score::Mate(n @ -2..=-1) => {
                    assert!(is_mated(&now, -n as u32), "not mated in {}: {}", -n, now.fen());
                    checked += 1;
                }
                _ => {}
            }
        }
        checked
    });
    assert!(result > 50, "only {result} mates came up");
}

// ----- draws ---------------------------------------------------------------

#[test]
fn a_winning_side_avoids_the_third_repetition() {
    let fen = "1k6/8/8/8/8/8/r7/6K1 w - - 0 1";
    let (now, history) = play(fen, "Kh1 Ka8 Kg1 Kb8 Kh1 Ka8 Kg1");
    let result = search(&now, &history, &depth(10));
    assert_ne!(now.san(result.best.unwrap()), "Kb8", "this would be a draw");
    assert!(!matches!(result.lines[0].score, Score::Cp(cp) if cp < 200));
    // Forced to play it, the engine knows what it means.
    let only = vec![now.parse_san("Kb8").unwrap()];
    let result = search(&now, &history, &Limits { only, ..depth(10) });
    assert_eq!(result.lines[0].score, Score::Cp(0));
}

#[test]
fn a_losing_side_takes_the_third_repetition() {
    let fen = "1k6/8/8/8/8/8/r7/6K1 b - - 0 1";
    let (now, history) = play(fen, "Ka8 Kh1 Kb8 Kg1 Ka8 Kh1 Kb8");
    let result = search(&now, &history, &depth(10));
    assert_eq!(now.san(result.best.unwrap()), "Kg1");
    assert_eq!(result.lines[0].score, Score::Cp(0));
}

#[test]
fn a_perpetual_check_is_a_draw() {
    // White is far behind but can give check on e8 and h5 for ever.
    let pos = pos("6k1/6p1/8/6PQ/8/8/1q1r4/7K w - - 0 1");
    let result = search(&pos, &[], &depth(14));
    assert_eq!(result.lines[0].score, Score::Cp(0), "{:?}", result.lines[0]);
}

#[test]
fn the_fifty_move_rule_counts() {
    // Won, but only two half-moves are left and no mate is that close.
    let result = search(&pos("8/8/8/3k4/8/8/8/R3K3 w - - 98 80"), &[], &depth(8));
    assert_eq!(result.lines[0].score, Score::Cp(0));
    // A pawn move starts the count again.
    let result = search(&pos("8/8/8/3k4/8/8/P7/R3K3 w - - 98 80"), &[], &depth(8));
    assert_eq!(result.lines[0].pv[0].from().to_string(), "a2", "{:?}", result.lines[0]);
    // Mate with the very last move still wins.
    let result = search(&pos("7k/8/6K1/8/8/8/8/R7 w - - 99 80"), &[], &depth(4));
    assert_eq!(result.lines[0].score, Score::Mate(1));
}

#[test]
fn stalemate_is_not_a_win() {
    // The greedy pawn push to c7 is stalemate, other moves win.
    let pos = pos("k7/8/KP6/8/8/8/8/8 w - - 0 1");
    let after = pos.after(pos.parse_san("b7+").unwrap());
    assert!(search(&after, &[], &depth(12)).best.is_some());
    // Queen against king: no move may stalemate.
    let queen = Position::from_fen("7k/8/8/6Q1/8/8/8/K7 w - - 0 1").unwrap();
    let mut now = queen;
    let mut history = Vec::new();
    for _ in 0..40 {
        let result = search(&now, &history, &nodes(60_000));
        let Some(best) = result.best else { break };
        history.push(now.hash());
        now.play(best);
    }
    assert!(
        now.in_check() && now.legal_moves().is_empty(),
        "no mate after 20 moves: {}",
        now.fen()
    );
}

#[test]
fn dead_positions_are_draws() {
    for fen in ["4k3/8/8/8/8/8/8/3BK3 w - - 0 1", "4k3/8/8/8/8/8/8/4K3 b - - 0 1"] {
        assert_eq!(search(&pos(fen), &[], &depth(6)).lines[0].score, Score::Cp(0), "{fen}");
    }
}

// ----- interface -----------------------------------------------------------

#[test]
fn several_lines_are_distinct_and_sorted() {
    let start = pos("r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10");
    for multipv in [1, 3, 5] {
        let result = search(&start, &[], &Limits { multipv, ..depth(8) });
        assert_eq!(result.lines.len(), multipv);
        assert_eq!(result.best, Some(result.lines[0].mv));
        for (i, line) in result.lines.iter().enumerate() {
            assert_eq!(line.pv[0], line.mv);
            assert!(result.lines[..i].iter().all(|other| other.mv != line.mv));
            assert!(i == 0 || result.lines[i - 1].score >= line.score);
        }
    }
    // Asking for more lines than there are moves is fine.
    let few = pos("7k/8/8/8/8/8/r7/7K w - - 0 1");
    assert_eq!(search(&few, &[], &Limits { multipv: 5, ..depth(5) }).lines.len(), 1);
}

/// Whenever somebody looks, the best move is first and none of the others looks better,
/// even in the middle of an iteration.
#[test]
fn a_list_of_lines_is_always_in_order() {
    let middle = "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10";
    let checks = [START_FEN, middle, "8/5pk1/3p2p1/3P3p/2r4P/6P1/5PK1/R7 w - - 0 40"].map(|fen| {
        std::thread::spawn(move || {
            with_large_stack(move || {
                let (pos, never) = (pos(fen), AtomicBool::new(false));
                let mut engine = Engine::new(1, 16);
                // At first many short searches, which end anywhere, then a long one.
                for nodes in (1000..60_000).step_by(1700).chain([1_500_000]) {
                    engine.clear();
                    let mut last = Vec::new();
                    let limits = Limits { nodes: Some(nodes), multipv: 4, ..Limits::default() };
                    let result = engine.search(&pos, &[], &limits, &never, &mut |info| {
                        assert!(info.lines.is_sorted_by(|a, b| a.score >= b.score), "{info:?}");
                        assert!(info.lines.is_empty() || info.lines.len() == 4);
                        last = info.lines.to_vec();
                    });
                    assert_eq!(result.lines, last);
                    assert_eq!(result.best, last.first().map(|line| line.mv));
                }
            });
        })
    });
    assert!(checks.into_iter().all(|check| check.join().is_ok()));
}

#[test]
fn only_the_requested_moves_are_considered() {
    let start = Position::start();
    let only = vec![start.parse_san("a3").unwrap(), start.parse_san("h4").unwrap()];
    let result = search(&start, &[], &Limits { only: only.clone(), multipv: 9, ..depth(6) });
    assert_eq!(result.lines.len(), 2);
    assert!(result.lines.iter().all(|line| only.contains(&line.mv)));
}

#[test]
fn limits_are_respected() {
    let start = Position::start();
    assert_eq!(search(&start, &[], &depth(7)).depth, 7);
    for limit in [1, 100, 5_000, 100_000] {
        let used = search(&start, &[], &nodes(limit)).nodes;
        assert!(used <= limit + 1, "{used} nodes instead of {limit}");
    }
    for ms in [30, 200] {
        let time = Duration::from_millis(ms);
        let begin = Instant::now();
        search(&start, &[], &Limits { move_time: Some(time), ..Limits::default() });
        let took = begin.elapsed();
        assert!(took >= time && took < time + Duration::from_millis(150), "{took:?} for {time:?}");
    }
    let clock = Clock {
        remaining: Duration::from_millis(500),
        increment: Duration::ZERO,
        moves_to_go: None,
    };
    let begin = Instant::now();
    search(&start, &[], &Limits { clock: Some(clock), ..Limits::default() });
    assert!(begin.elapsed() < Duration::from_millis(400), "{:?}", begin.elapsed());
}

#[test]
fn thinks_until_the_best_move_is_clear() {
    let think = |fen: &str, longest: u64| {
        let until_clear = Some(Duration::from_millis(longest));
        let begin = Instant::now();
        search(&pos(fen), &[], &Limits { until_clear, ..Limits::default() });
        begin.elapsed()
    };
    let only_move = "7k/8/8/8/8/8/4q3/7K w - - 0 1";
    assert_eq!(pos(only_move).legal_moves().len(), 1);
    let mate_in_one = "6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1";
    for fen in [only_move, mate_in_one] {
        let took = think(fen, 6000);
        assert!(took < Duration::from_millis(500), "{took:?} for {fen}");
    }
    let took = think(ferrum_core::START_FEN, 900);
    let expected = Duration::from_millis(80)..Duration::from_millis(1050);
    assert!(expected.contains(&took), "{took:?}");
}

#[test]
fn stops_at_once_when_asked_to() {
    for (threads, fen) in [
        (1, ferrum_core::START_FEN),
        (4, ferrum_core::START_FEN),
        // Captures alone never come to an end here.
        (2, "qqqqkqqq/qqqqqqqq/8/8/8/8/QQQQQQQQ/QQQQKQQQ w - - 0 1"),
    ] {
        let pos = pos(fen);
        let took = with_large_stack(move || {
            let mut engine = Engine::new(threads, 16);
            let stop = AtomicBool::new(false);
            std::thread::scope(|scope| {
                let asked = scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(120));
                    stop.store(true, Relaxed);
                    Instant::now()
                });
                let result = engine.search(&pos, &[], &Limits::default(), &stop, &mut |_| {});
                assert!(pos.is_legal(result.best.unwrap()));
                asked.join().unwrap().elapsed()
            })
        });
        assert!(took < Duration::from_millis(150), "{took:?} with {threads} threads on {fen}");
    }
}

#[test]
fn a_search_that_is_stopped_before_it_starts_still_has_a_move() {
    let result = with_large_stack(|| {
        let stop = AtomicBool::new(true);
        let start = Position::start();
        Engine::new(2, 4).search(&start, &[], &Limits::default(), &stop, &mut |_| {})
    });
    assert!(Position::start().is_legal(result.best.unwrap()));
}

#[test]
fn a_single_thread_is_deterministic() {
    let middlegame = pos("r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2PP1N2/PP3PPP/RNBQR1K1 b - - 1 7");
    let (a, b) = (search(&middlegame, &[], &depth(9)), search(&middlegame, &[], &depth(9)));
    assert_eq!((a.nodes, a.best, a.lines), (b.nodes, b.best, b.lines));
}

#[test]
fn several_threads_find_the_same_mate() {
    let mate = pos("2rr3k/pp3pp1/1nnqbN1p/3pN3/2pP4/2P3Q1/PPB4P/R4RK1 w - - 0 1");
    let result = with_large_stack(move || {
        let mut engine = Engine::new(4, 16);
        let limits = Limits { move_time: Some(Duration::from_millis(300)), ..Limits::default() };
        engine.search(&mate, &[], &limits, &AtomicBool::new(false), &mut |_| {})
    });
    assert_eq!(result.lines[0].score, Score::Mate(2));
}

/// Boards that can only come from the position editor.
#[test]
fn copes_with_impossible_boards() {
    for fen in [
        "qqqqkqqq/qqqqqqqq/qqqqqqqq/8/8/QQQQQQQQ/QQQQQQQQ/QQQQKQQQ w - - 0 1",
        "nnnnknnn/nnnnnnnn/pppppppp/PPPPPPPP/pppppppp/PPPPPPPP/NNNNNNNN/NNNNKNNN b - - 0 1",
        "rrrrkrrr/8/8/8/8/8/8/RRRRKRRR w - - 0 1",
        "QQQQQQQQ/QQQQQQQQ/QQQQQQQQ/QQQQQQQQ/8/8/PPPPPPPP/K1k5 w - - 0 1",
        "4k3/PPPPPPPP/8/8/8/8/pppppppp/4K3 w - - 0 1",
        "bbbbkbbb/bbbbbbbb/8/8/8/8/8/K7 w - - 0 1",
        "k7/8/8/8/8/8/8/K1BBBBBB w - - 0 1",
    ] {
        let Ok(board) = Position::from_fen(fen) else { continue };
        if board.outcome().is_some() {
            continue;
        }
        let result = search(&board, &[], &nodes(30_000));
        let best = result.best.unwrap_or(Move::NONE);
        assert!(board.is_legal(best), "{fen}: {best}");
    }
}

/// This ending is solved, so no search is needed to see how it ends.
#[test]
fn announces_the_mate_with_bishop_and_knight() {
    let result = search(&pos("7k/8/8/8/8/8/8/K1B1N3 w - - 0 1"), &[], &nodes(2_000));
    assert_eq!(result.lines[0].score, Score::Mate(27));
    assert_eq!(result.lines[0].pv.len(), 2 * 27 - 1);
    // Not in time for the fifty-move rule.
    let result = search(&pos("7k/8/8/8/8/8/8/K1B1N3 w - - 48 90"), &[], &nodes(2_000));
    assert_eq!(result.lines[0].score, Score::Cp(0));
    let result = search(&pos("7k/8/8/8/8/8/8/K1B1N3 w - - 47 90"), &[], &nodes(2_000));
    assert_eq!(result.lines[0].score, Score::Mate(27));
}

/// An overwhelming advantage has to be converted, not only enjoyed.
#[test]
fn overwhelming_material_wins_quickly() {
    for fen in [
        "4k3/8/8/8/8/8/8/QQQ1K3 w - - 0 1",
        "4k3/pppppppp/8/8/8/8/8/QQQQKQQQ w - - 0 1",
        "8/8/8/4k3/8/8/8/R3K2R w - - 0 1",
        "8/8/3k4/8/8/8/8/2B1KB2 w - - 0 1",
        "8/8/3k4/8/8/8/8/1NB1K3 w - - 0 1",
        "8/8/3k4/8/8/8/8/4KBN1 w - - 0 1",
    ] {
        let outcome = with_large_stack(move || {
            let mut engine = Engine::new(1, 16);
            let never = AtomicBool::new(false);
            let mut now = Position::from_fen(fen).unwrap();
            let mut history = Vec::new();
            for _ in 0..100 {
                let result = engine.search(&now, &history, &nodes(25_000), &never, &mut |_| {});
                let Some(best) = result.best else { break };
                history.push(now.hash());
                now.play(best);
            }
            now
        });
        let mated = outcome.in_check() && outcome.legal_moves().is_empty();
        assert!(mated && outcome.turn() == Color::Black, "{fen} ended in {}", outcome.fen());
    }
}
