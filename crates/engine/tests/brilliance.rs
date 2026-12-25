//! Checks the mode that plays for brilliant moves: it has to find them, and it
//! must not throw games away for them.

use ferrum_core::{Move, Position};
use ferrum_engine::brilliant::is_sacrifice;
use ferrum_engine::uci::{BENCH_POSITIONS, with_large_stack};
use ferrum_engine::{Engine, Info, Limits, Score, SearchResult};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

fn pos(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen}: {e}"))
}

fn nodes(nodes: u64) -> Limits {
    Limits { nodes: Some(nodes), ..Limits::default() }
}

/// Runs something with an engine on a thread that is large enough for it.
fn with_engine<T: Send + 'static>(
    threads: usize,
    work: impl FnOnce(&mut Engine) -> T + Send + 'static,
) -> T {
    with_large_stack(move || work(&mut Engine::new(threads, 16)))
}

fn find(engine: &mut Engine, pos: &Position, limits: &Limits) -> SearchResult {
    let never = AtomicBool::new(false);
    engine.search_for_brilliance(pos, None, &[], limits, &never, &mut |_| {})
}

#[test]
fn famous_brilliant_moves_are_played_and_recognised() {
    with_engine(1, |engine| {
        for (fen, san, bait) in [
            // Byrne - Fischer, 1956: the queen is left behind.
            ("r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17", "Be6", "Bxb6"),
            // Morphy - Duke Karl and Count Isouard, 1858.
            ("4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16", "Qb8+", "Nxb8"),
            // Greek gift.
            ("r1bq1rk1/pppn1ppp/4p3/3pP3/1b1P4/2NB1N2/PPP2PPP/R1BQK2R w KQ - 0 8", "Bxh7+", "Kxh7"),
            // The end of a smothered mate.
            ("r2r3k/6pp/7N/8/2Q5/8/6PP/6K1 w - - 0 1", "Qg8+", "Rxg8"),
        ] {
            let pos = pos(fen);
            engine.clear();
            let result = find(engine, &pos, &nodes(400_000));
            assert_eq!(pos.san(result.best.unwrap()), san);
            let next = pos.after(result.best.unwrap());
            let bait = next.parse_san(bait).unwrap();
            let sacrifice = result.sacrifice.unwrap();
            assert!(sacrifice.is_brilliant(Some(bait)), "{san} in {fen}");
            // Whoever has a choice may see that it is better not to take it.
            if next.legal_moves().len() == 1 {
                assert!(sacrifice.is_brilliant(None), "{san} in {fen}");
            }
        }
    });
}

#[test]
fn normal_moves_are_not_called_brilliant() {
    with_engine(1, |engine| {
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            // Takes a queen for nothing.
            "rnb1kbnr/ppp2ppp/8/3q4/8/2N5/PPPP1PPP/R1BQKBNR w KQkq - 0 4",
            // Mates without giving anything away.
            "6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1",
            // Far ahead there is no need to show off.
            "6k1/8/8/8/8/8/RQ6/1R4K1 w - - 0 1",
        ] {
            let result = find(engine, &pos(fen), &nodes(60_000));
            assert!(result.sacrifice.is_none(), "{} in {fen}", result.best.unwrap());
        }
    });
}

/// How much worse a move is than the best one, in points.
fn cost(engine: &mut Engine, pos: &Position, mv: Move, nodes: u64) -> f64 {
    let never = AtomicBool::new(false);
    let mut value = |only: Vec<Move>| {
        let limits = Limits { nodes: Some(nodes), only, ..Limits::default() };
        engine.search(pos, &[], &limits, &never, &mut |_| {}).lines[0].score
    };
    value(Vec::new()).expected_points() - value(vec![mv]).expected_points()
}

#[test]
fn no_game_is_thrown_away() {
    with_engine(1, |engine| {
        for fen in BENCH_POSITIONS {
            let pos = pos(fen);
            engine.clear();
            let result = find(engine, &pos, &nodes(60_000));
            let mv = result.best.unwrap();
            engine.clear();
            let cost = cost(engine, &pos, mv, 150_000);
            assert!(cost < 0.12, "{} in {fen} costs {cost:.3} points", pos.san(mv));
        }
    });
}

#[test]
fn hopeless_sacrifices_are_left_alone() {
    // Every sacrifice here just loses a piece, and the engine knows.
    with_engine(1, |engine| {
        let pos = pos("r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3");
        let result = find(engine, &pos, &nodes(100_000));
        let mv = result.best.unwrap();
        assert!(!is_sacrifice(&pos, mv, None), "{}", pos.san(mv));
    });
}

#[test]
fn limits_are_respected() {
    with_engine(2, |engine| {
        let fen = "r1bq1rk1/ppp2ppp/2np1n2/2b1p3/2B1P3/2PP1N2/PP3PPP/RNBQR1K1 b - - 1 7";
        let pos = pos(fen);
        for limit in [1, 100, 5000, 100_000] {
            let result = find(engine, &pos, &nodes(limit));
            assert!(pos.is_legal(result.best.unwrap()));
            assert!(result.nodes <= limit + limit / 10 + 2000, "{} of {limit}", result.nodes);
        }
        let shallow = Limits { depth: Some(6), ..Limits::default() };
        assert!(find(engine, &pos, &shallow).depth <= 6);

        let ms = Duration::from_millis;
        let start = Instant::now();
        find(engine, &pos, &Limits { move_time: Some(ms(300)), ..Limits::default() });
        assert!((ms(150)..ms(800)).contains(&start.elapsed()), "{:?}", start.elapsed());
        let start = Instant::now();
        find(engine, &pos, &Limits { until_clear: Some(ms(600)), ..Limits::default() });
        assert!(start.elapsed() < ms(1100), "{:?}", start.elapsed());
    });
}

#[test]
fn it_can_be_interrupted_at_any_time() {
    with_engine(2, |engine| {
        let pos = pos("r1b1k2r/ppq2pp1/n1p4p/2b1P3/2NN4/2P3P1/PP3PB1/R1BQK2R w KQkq - 1 15");
        let long = Limits { move_time: Some(Duration::from_secs(60)), ..Limits::default() };
        for ms in [0, 30, 200, 700] {
            let stop = AtomicBool::new(false);
            let start = Instant::now();
            let result = std::thread::scope(|scope| {
                scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(ms));
                    stop.store(true, Relaxed);
                });
                engine.search_for_brilliance(&pos, None, &[], &long, &stop, &mut |_| {})
            });
            assert!(pos.is_legal(result.best.unwrap()));
            assert!(start.elapsed() < Duration::from_millis(ms + 500), "{:?}", start.elapsed());
        }
    });
}

#[test]
fn positions_without_a_choice() {
    with_engine(1, |engine| {
        let over = find(engine, &pos("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"), &nodes(1000));
        assert_eq!(over.best, None);
        assert_eq!(over.sacrifice, None);
        let only = find(engine, &pos("7k/8/5K2/8/8/8/8/6R1 b - - 0 1"), &nodes(5000));
        assert_eq!(only.best.unwrap().to_string(), "h8h7");
    });
}

#[test]
fn reports_make_sense() {
    with_engine(1, |engine| {
        let pos = pos("r1b1k2r/ppq2pp1/n1p4p/2b1P3/2NN4/2P3P1/PP3PB1/R1BQK2R w KQkq - 1 15");
        let never = AtomicBool::new(false);
        let (mut last_nodes, mut last_line) = (0, None);
        let limits = nodes(300_000);
        let result = engine.search_for_brilliance(&pos, None, &[], &limits, &never, &mut |info| {
            assert!(info.nodes >= last_nodes, "{} after {last_nodes}", info.nodes);
            assert!(info.lines.len() <= 1);
            last_nodes = info.nodes;
            last_line = info.lines.first().cloned();
        });
        assert_eq!(last_nodes, result.nodes);
        assert_eq!(last_line.as_ref(), result.lines.first());
        assert_eq!(result.best, last_line.map(|line| line.mv));
        // The evaluation is real and does not contain any imagined reward.
        assert!(matches!(result.lines[0].score, Score::Cp(_)));
    });
}

/// Analyses a position without any limit until `enough`, or for so many seconds.
fn analyse(
    engine: &mut Engine,
    pos: &Position,
    multipv: usize,
    seconds: u64,
    mut enough: impl FnMut(&Info) -> bool,
) -> SearchResult {
    let (stop, start) = (AtomicBool::new(false), Instant::now());
    let limits = Limits { multipv, ..Limits::default() };
    let lines = multipv.min(pos.legal_moves().len());
    engine.search_for_brilliance(pos, None, &[], &limits, &stop, &mut |info| {
        // However it is arranged, it stays a proper analysis.
        assert!(info.lines.is_empty() || info.lines.len() == lines);
        let others = &info.lines[usize::from(info.sacrifice.is_some())..];
        assert!(others.is_sorted_by(|a, b| a.score >= b.score), "{others:?}");
        for (index, line) in info.lines.iter().enumerate() {
            assert!(info.lines[..index].iter().all(|other| other.mv != line.mv));
            assert_eq!(line.pv.first(), Some(&line.mv));
        }
        if enough(info) || start.elapsed() > Duration::from_secs(seconds) {
            stop.store(true, Relaxed);
        }
    })
}

#[test]
fn an_analysis_finds_brilliant_moves_as_well() {
    for threads in [1, 3] {
        with_engine(threads, move |engine| {
            for (fen, san, bait) in [
                ("r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17", "Be6", "Bxb6"),
                ("4kb1r/p2n1ppp/4q3/4p1B1/4P3/1Q6/PPP2PPP/2KR4 w k - 1 16", "Qb8+", "Nxb8"),
            ] {
                let pos = pos(fen);
                let mv = pos.parse_san(san).unwrap();
                engine.clear();
                let result = analyse(engine, &pos, 3, 30, |info| info.sacrifice.is_some());
                assert_eq!(result.best, Some(mv), "{fen}");
                assert_eq!(result.lines[0].mv, mv);
                assert!(
                    result
                        .sacrifice
                        .unwrap()
                        .bait
                        .contains(&pos.after(mv).parse_san(bait).unwrap())
                );
            }
        });
    }
}

#[test]
fn an_analysis_without_brilliant_moves_is_a_normal_one() {
    with_engine(2, |engine| {
        for fen in [
            "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
            "rnb1kbnr/ppp2ppp/8/3q4/8/2N5/PPPP1PPP/R1BQKBNR w KQkq - 0 4",
            "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3",
            // Only one move, and none at all.
            "7k/8/5K2/8/8/8/8/6R1 b - - 0 1",
            "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1",
        ] {
            let pos = pos(fen);
            let result = analyse(engine, &pos, 2, 1, |info| {
                assert_eq!(info.sacrifice, None, "{fen}");
                false
            });
            assert_eq!(result.sacrifice, None);
            assert_eq!(result.best.is_some(), !pos.legal_moves().is_empty());
            assert!(result.lines.is_sorted_by(|a, b| a.score >= b.score), "{fen}");
        }
    });
}

#[test]
fn a_move_that_was_played_can_be_judged() {
    with_engine(1, |engine| {
        let never = AtomicBool::new(false);
        let mut judge = |fen: &str, san: &str| {
            let pos = pos(fen);
            let mv = pos.parse_san(san).unwrap();
            engine.clear();
            let verdict = engine.judge_sacrifice(&pos, None, mv, &[], &nodes(600_000), &never);
            verdict.map(|sacrifice| (pos.after(mv), sacrifice))
        };
        let greek = "r1bq1rk1/pppn1ppp/4p3/3pP3/1b1P4/2NB1N2/PPP2PPP/R1BQK2R w KQ - 0 8";
        let (next, sacrifice) = judge(greek, "Bxh7+").expect("it is sound");
        // It is brilliant if Black takes the bishop, and there is hardly anything else.
        assert!(sacrifice.is_brilliant(sacrifice.bait.first().copied()));
        assert_eq!(sacrifice.bait, [next.parse_san("Kxh7").unwrap()]);
        // A normal move, and a sacrifice that is just a mistake.
        assert_eq!(judge(greek, "O-O"), None);
        assert_eq!(judge(greek, "Bg6"), None);
    });
}
