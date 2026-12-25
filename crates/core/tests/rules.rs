//! The rules of chess, checked against published node counts, brute force and
//! hand-picked positions.

use ferrum_core::*;

fn pos(fen: &str) -> Position {
    Position::from_fen(fen).unwrap_or_else(|e| panic!("{fen}: {e}"))
}

fn sq(name: &str) -> Square {
    name.parse().unwrap()
}

fn has_move(pos: &Position, uci: &str) -> bool {
    pos.parse_uci(uci).is_some()
}

/// The six standard perft positions with their node counts from depth 1.
const PERFT: &[(&str, &[u64])] = &[
    (START_FEN, &[20, 400, 8_902, 197_281, 4_865_609, 119_060_324]),
    (
        "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
        &[48, 2_039, 97_862, 4_085_603, 193_690_690],
    ),
    ("8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1", &[14, 191, 2_812, 43_238, 674_624, 11_030_083]),
    (
        "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
        &[6, 264, 9_467, 422_333, 15_833_292],
    ),
    (
        "rnbq1k1r/pp1Pbppp/2p5/8/2B5/8/PPP1NnPP/RNBQK2R w KQ - 1 8",
        &[44, 1_486, 62_379, 2_103_487, 89_941_194],
    ),
    (
        "r4rk1/1pp1qppp/p1np1n2/2b1p1B1/2B1P1b1/P1NP1N2/1PP1QPPP/R4RK1 w - - 0 10",
        &[46, 2_079, 89_890, 3_894_594, 164_075_551],
    ),
];

/// Small positions that each target one classic move generator bug.
const PERFT_SPECIAL: &[(&str, u32, u64)] = &[
    // En passant captures that would expose the king.
    ("3k4/3p4/8/K1P4r/8/8/8/8 b - - 0 1", 6, 1_134_888),
    ("8/8/4k3/8/2p5/8/B2P1K2/8 w - - 0 1", 6, 1_038_514),
    // En passant that gives check.
    ("8/8/1k6/2b5/2pP4/8/5K2/8 b - d3 0 1", 6, 1_440_467),
    // Castling that gives check, loses its rights, or is prevented.
    ("5k2/8/8/8/8/8/8/4K2R w K - 0 1", 6, 661_072),
    ("3k4/8/8/8/8/8/8/R3K3 w Q - 0 1", 6, 803_711),
    ("r3k2r/1b4bq/8/8/8/8/7B/R3K2R w KQkq - 0 1", 4, 1_274_206),
    ("r3k2r/8/3Q4/8/8/5q2/8/R3K2R b KQkq - 0 1", 4, 1_720_476),
    // Promotions out of check, to give check, and underpromotions.
    ("2K2r2/4P3/8/8/8/8/8/3k4 w - - 0 1", 6, 3_821_001),
    ("4k3/1P6/8/8/8/8/K7/8 w - - 0 1", 6, 217_342),
    ("8/P1k5/K7/8/8/8/8/8 w - - 0 1", 6, 92_683),
    // Discovered check, stalemates and checkmates.
    ("8/8/1P2K3/8/2n5/1q6/8/5k2 b - - 0 1", 5, 1_004_658),
    ("K1k5/8/P7/8/8/8/8/8 w - - 0 1", 6, 2_217),
    ("8/k1P5/8/1K6/8/8/8/8 w - - 0 1", 7, 567_584),
    ("8/8/2k5/5q2/5n2/8/5K2/8 b - - 0 1", 4, 23_527),
];

#[test]
fn perft_matches_established_counts() {
    // Large depths run in the ignored test below.
    check_perft(3_000_000);
}

#[test]
#[ignore = "takes several seconds; run with --ignored"]
fn perft_deep() {
    check_perft(u64::MAX);
}

/// Positions are independent, so each one gets its own thread.
fn check_perft(limit: u64) {
    std::thread::scope(|scope| {
        for (fen, counts) in PERFT {
            scope.spawn(move || {
                let p = pos(fen);
                for (i, expected) in counts.iter().enumerate().filter(|(_, n)| **n <= limit) {
                    assert_eq!(perft(&p, i as u32 + 1), *expected, "depth {} of {fen}", i + 1);
                }
                // Mirroring colours must not change anything.
                assert_eq!(perft(&p.color_flipped(), 3), counts[2], "mirrored {fen}");
            });
        }
        for (fen, depth, expected) in PERFT_SPECIAL.iter().filter(|(_, _, n)| *n <= limit) {
            scope.spawn(move || {
                assert_eq!(perft(&pos(fen), *depth), *expected, "depth {depth} of {fen}");
                assert_eq!(perft(&pos(fen).color_flipped(), *depth), *expected, "mirrored {fen}");
            });
        }
    });
}

/// Visits every position up to `depth` plies from the start.
fn visit(p: &Position, depth: u32, f: &mut impl FnMut(&Position)) {
    f(p);
    if depth > 0 {
        for mv in &p.legal_moves() {
            visit(&p.after(*mv), depth - 1, f);
        }
    }
}

const TRICKY: &[&str] = &[
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 w - - 0 1",
    "r3k2r/Pppp1ppp/1b3nbN/nP6/BBP1P3/q4N2/Pp1P2PP/R2Q1RK1 w kq - 0 1",
    "8/8/1k6/2b5/2pP4/8/5K2/8 b - d3 0 1",
    "rnb2k1r/pp1Pbppp/2p5/q7/2B5/8/PPPQNnPP/RNB1K2R w KQ - 3 9",
    "8/8/k7/2QQQ3/8/8/3qqq2/7K b - - 0 1",
];

/// The incrementally maintained state must equal one built from scratch, and
/// the hash must identify the position.
#[test]
fn incremental_state_matches_a_fresh_position() {
    for fen in TRICKY {
        visit(&pos(fen), 2, &mut |p| {
            let fresh = Position::from_setup(&p.to_setup()).expect("reachable positions are legal");
            assert_eq!(p.hash(), fresh.hash(), "{p:?}");
            assert_eq!(p.pawn_hash(), fresh.pawn_hash());
            assert_eq!(p.minor_hash(), fresh.minor_hash());
            for color in Color::ALL {
                assert_eq!(p.nonpawn_hash(color), fresh.nonpawn_hash(color));
            }
            assert_eq!(p.checkers(), fresh.checkers());
            assert_eq!(p.pinned(), fresh.pinned());
            assert_eq!(p.threats(), fresh.threats());
            assert_eq!(p, &pos(&p.fen()));
        });
    }
}

/// `is_legal` has to accept exactly the generated moves among all 65536
/// encodings, because the engine feeds it unverified hash table entries.
#[test]
fn legality_check_agrees_with_the_generator() {
    for fen in TRICKY {
        visit(&pos(fen), 1, &mut |p| {
            let legal = p.legal_moves();
            for bits in 0..=u16::MAX {
                let mv = Move::from_bits(bits);
                assert_eq!(p.is_legal(mv), legal.contains(&mv), "{mv} ({bits:#x}) in {p:?}");
            }
        });
    }
}

#[test]
fn noisy_and_quiet_moves_partition_the_legal_moves() {
    for fen in TRICKY {
        visit(&pos(fen), 2, &mut |p| {
            let (mut noisy, mut quiet) = (MoveList::new(), MoveList::new());
            p.generate_noisy(&mut noisy);
            p.generate_quiet(&mut quiet);
            assert!(noisy.iter().all(|m| m.is_noisy()));
            assert!(quiet.iter().all(|m| !m.is_noisy()));
            assert_eq!(noisy.len() + quiet.len(), p.legal_moves().len());
        });
    }
}

#[test]
fn check_prediction_matches_reality() {
    for fen in TRICKY {
        visit(&pos(fen), 2, &mut |p| {
            for mv in &p.legal_moves() {
                assert_eq!(p.gives_check(*mv), p.after(*mv).in_check(), "{mv} in {p:?}");
            }
        });
    }
}

/// Transpositions reach the same hash; different positions get different ones.
#[test]
fn hashing_identifies_positions() {
    let mut a = Position::start();
    let mut b = Position::start();
    for uci in ["g1f3", "g8f6", "b1c3", "b8c6"] {
        a.play(a.parse_uci(uci).unwrap());
    }
    for uci in ["b1c3", "b8c6", "g1f3", "g8f6"] {
        b.play(b.parse_uci(uci).unwrap());
    }
    assert_eq!(a.hash(), b.hash());

    let base = pos("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    for other in ["w KQk -", "w Qkq -", "w - -", "b KQkq -"] {
        let p = pos(&format!("r3k2r/8/8/8/8/8/8/R3K2R {other} 0 1"));
        assert_ne!(p.hash(), base.hash(), "{other}");
    }

    let mut seen = std::collections::HashMap::new();
    visit(&Position::start(), 3, &mut |p| {
        let key = p.fen().rsplitn(3, ' ').nth(2).unwrap().to_string();
        assert_eq!(*seen.entry(p.hash()).or_insert(key.clone()), key, "hash collision");
    });
}

#[test]
fn en_passant_square_counts_only_when_capturable() {
    // No black pawn can reach e3, so the position repeats without it.
    let with = pos("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1");
    let without = pos("rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1");
    assert_eq!(with.hash(), without.hash());
    let real = pos("rnbqkbnr/ppp1pppp/8/8/3pP3/8/PPPP1PPP/RNBQKBNR b KQkq e3 0 1");
    assert_eq!(real.en_passant(), Some(sq("e3")));
    assert!(has_move(&real, "d4e3"));
}

#[test]
fn en_passant_that_exposes_the_king_is_illegal() {
    // Both pawns leave the fifth rank at once and uncover the rook.
    let p = pos("8/8/8/K2pP2r/8/8/8/7k w - d6 0 1");
    assert!(!has_move(&p, "e5d6"));
    assert_eq!(p.en_passant(), None);
    // The same without the rook is fine and removes the pawn beside us.
    let p = pos("8/8/8/K2pP3/8/8/8/7k w - d6 0 1");
    let after = p.after(p.parse_uci("e5d6").unwrap());
    assert_eq!(after.fen(), "8/8/3P4/K7/8/8/8/7k b - - 0 1");
    // Capturing en passant may be the only answer to a pawn check.
    let p = pos("8/8/8/2k5/3Pp3/8/8/4K3 b - d3 0 1");
    assert!(p.in_check());
    assert!(has_move(&p, "e4d3"));
    // It expires after one move.
    let later = p.after(p.parse_uci("c5b5").unwrap());
    assert_eq!(later.en_passant(), None);
}

#[test]
fn castling_rules() {
    let p = pos("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
    assert!(has_move(&p, "e1g1") && has_move(&p, "e1c1"));
    let short = p.after(p.parse_uci("e1g1").unwrap());
    assert_eq!(short.fen(), "r3k2r/8/8/8/8/8/8/R4RK1 b kq - 1 1");
    let long = short.after(short.parse_uci("e8c8").unwrap());
    assert_eq!(long.fen(), "2kr3r/8/8/8/8/8/8/R4RK1 w - - 2 2");

    // Not out of, through or into check, nor through pieces.
    assert!(!has_move(&pos("4k3/8/8/8/4r3/8/8/R3K2R w KQ - 0 1"), "e1g1"));
    let through = pos("4k3/8/8/8/5r2/8/8/R3K2R w KQ - 0 1");
    assert!(!has_move(&through, "e1g1") && has_move(&through, "e1c1"));
    let into = pos("4k3/8/8/8/6r1/8/8/R3K2R w KQ - 0 1");
    assert!(!has_move(&into, "e1g1") && has_move(&into, "e1c1"));
    assert!(!has_move(&pos("4k3/8/8/8/8/8/8/RN2K1NR w KQ - 0 1"), "e1c1"));
    // An attack on b1 does not matter for the king.
    assert!(has_move(&pos("1r2k3/8/8/8/8/8/8/R3K3 w Q - 0 1"), "e1c1"));

    // Rights vanish when the king or a rook moves or the rook is captured.
    let moved = p.after(p.parse_uci("h1h8").unwrap());
    assert_eq!(moved.castling(), CastlingRights::WHITE_QUEEN.with(CastlingRights::BLACK_QUEEN));
    let moved = p.after(p.parse_uci("e1e2").unwrap());
    assert_eq!(moved.castling(), CastlingRights::BLACK_KING.with(CastlingRights::BLACK_QUEEN));
}

#[test]
fn promotions() {
    let p = pos("1n5k/P7/8/8/8/8/8/K7 w - - 0 1");
    let moves: Vec<String> = p.legal_moves().iter().map(ToString::to_string).collect();
    for uci in ["a7a8q", "a7a8r", "a7a8b", "a7a8n", "a7b8q", "a7b8r", "a7b8b", "a7b8n"] {
        assert!(moves.contains(&uci.to_string()), "{uci}");
    }
    assert!(p.parse_uci("a7a8").is_none(), "a promotion must name its piece");
    let after = p.after(p.parse_uci("a7b8n").unwrap());
    assert_eq!(after.fen(), "1N5k/8/8/8/8/8/8/K7 b - - 0 1");
}

#[test]
fn double_check_only_allows_king_moves() {
    let p = pos("4k3/8/8/8/7q/8/3n4/4K2R w - - 0 1");
    assert!(p.in_check());
    let p2 = pos("4k3/8/5N2/8/8/8/8/K3R3 b - - 0 1");
    assert_eq!(p2.checkers().count(), 2);
    assert!(p2.legal_moves().iter().all(|m| m.from() == sq("e8")));
}

#[test]
fn checkmate_and_stalemate() {
    let mate = pos("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3");
    assert_eq!(mate.outcome(), Some(Outcome::Checkmate { winner: Color::Black }));
    let smothered = pos("6rk/5Npp/8/8/8/8/8/K7 b - - 0 1");
    assert_eq!(smothered.outcome(), Some(Outcome::Checkmate { winner: Color::White }));
    let stalemate = pos("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1");
    assert_eq!(stalemate.outcome(), Some(Outcome::Stalemate));
    assert_eq!(pos(START_FEN).outcome(), None);
    // Mate on the hundredth half-move still counts as mate.
    let late = pos("7k/6Q1/6K1/8/8/8/8/8 b - - 100 80");
    assert_eq!(late.outcome(), Some(Outcome::Checkmate { winner: Color::White }));
}

#[test]
fn fifty_move_rule() {
    let p = pos("7k/8/8/8/8/8/R7/K7 w - - 99 80");
    assert_eq!(p.outcome(), None);
    let after = p.after(p.parse_uci("a2b2").unwrap());
    assert_eq!(after.outcome(), Some(Outcome::Draw(DrawReason::FiftyMoves)));
    // Captures and pawn moves reset the counter.
    let p = pos("7k/8/8/8/8/8/Rp6/K7 w - - 99 80");
    assert_eq!(p.after(p.parse_uci("a2b2").unwrap()).halfmove_clock(), 0);
    let p = pos("7k/8/8/8/8/8/R4P2/K7 w - - 40 80");
    assert_eq!(p.after(p.parse_uci("f2f3").unwrap()).halfmove_clock(), 0);
}

#[test]
fn insufficient_material() {
    for (fen, drawn) in [
        ("4k3/8/8/8/8/8/8/4K3 w - - 0 1", true),
        ("4k3/8/8/8/8/8/8/4KB2 w - - 0 1", true),
        ("4k3/8/8/8/8/8/8/4KN2 w - - 0 1", true),
        // Bishops on squares of one colour can never mate, however many.
        ("2b1k3/8/8/8/8/8/8/4KB2 w - - 0 1", true),
        ("4k3/8/8/8/8/2B5/8/B3K3 w - - 0 1", true),
        ("4kb2/8/8/8/8/8/8/4KB2 w - - 0 1", false),
        // Two knights cannot force mate, but mate is possible.
        ("4k3/8/8/8/8/8/8/3NKN2 w - - 0 1", false),
        ("4k3/8/8/8/8/8/4P3/4K3 w - - 0 1", false),
        ("4k3/8/8/8/8/8/8/R3K3 w - - 0 1", false),
    ] {
        assert_eq!(pos(fen).insufficient_material(), drawn, "{fen}");
    }
}

#[test]
fn editor_problems_are_explained() {
    let problems = |fen: &str| Setup::from_fen(fen).unwrap().problems();
    assert_eq!(
        problems("8/8/8/8/8/8/8/8 w - - 0 1"),
        [Problem::MissingKing(Color::White), Problem::MissingKing(Color::Black)]
    );
    assert_eq!(
        problems("4k3/8/8/8/8/8/8/K3K2K w - - 0 1"),
        [Problem::TooManyKings(Color::White, 3)]
    );
    assert_eq!(
        problems("P3k2p/8/8/8/8/8/8/4K3 w - - 0 1"),
        [Problem::PawnsOnBackRank(vec![sq("a8"), sq("h8")])]
    );
    assert_eq!(problems("8/8/8/3kK3/8/8/8/8 w - - 0 1"), [Problem::KingsTouching]);
    assert_eq!(
        problems("4k3/8/8/8/8/8/8/4RK2 w - - 0 1"),
        [Problem::OpponentInCheck(Color::Black)]
    );
    assert!(problems("4k3/8/8/8/8/8/8/4RK2 b - - 0 1").is_empty());
    for problem in problems("PPPPPPPP/8/8/8/8/8/8/8 w - - 0 1") {
        assert!(problem.to_string().len() > 10);
    }
}

#[test]
fn useless_editor_settings_are_ignored_with_a_warning() {
    let setup = Setup::from_fen("4k3/8/8/8/8/8/8/4K2R w KQk e6 0 1").unwrap();
    assert!(setup.problems().is_empty());
    assert_eq!(
        setup.warnings(),
        [
            Warning::CastlingIgnored(CastlingRights::WHITE_QUEEN),
            Warning::CastlingIgnored(CastlingRights::BLACK_KING),
            Warning::EnPassantImpossible(sq("e6")),
        ]
    );
    let p = Position::from_setup(&setup).unwrap();
    assert_eq!(p.castling(), CastlingRights::WHITE_KING);
    assert_eq!(p.en_passant(), None);
}

/// Boards full of queens exceed the 218 moves possible in real games.
#[test]
fn artificial_boards_fit_the_move_list() {
    let record = pos("R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1");
    assert_eq!(record.legal_moves().len(), 218);

    // Climb towards the worst case: change one square at a time and keep
    // whatever does not reduce the number of moves. The black king is
    // sheltered by its own knights so that it is never left in check.
    let mut seed = 0xACE1_2026_u64;
    let mut random = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut worst = 0;
    for _ in 0..4 {
        let mut setup = Setup::from_fen("8/8/8/8/8/8/3K2nn/6nk w - - 0 1").unwrap();
        let mut most = 0;
        for _ in 0..15_000 {
            let target = Square::new(random(64) as u8);
            let before = setup.get(target);
            if before.is_some_and(|p| p.color() == Color::Black || p == Piece::WhiteKing) {
                continue;
            }
            let options = [None, Some(Piece::WhiteQueen), Some(Piece::WhiteKnight)];
            setup.set(target, options[random(3) as usize]);
            match Position::from_setup(&setup) {
                Ok(p) if p.legal_moves().len() >= most => most = p.legal_moves().len(),
                _ => setup.set(target, before),
            }
        }
        worst = worst.max(most);
    }
    assert!(worst > 218, "the climb should beat the record for real games, got {worst}");
    assert!(worst < 450, "{worst} moves come too close to the capacity of the move list");
}

#[test]
fn static_exchange_evaluation() {
    const VALUES: [i32; 6] = [100, 300, 300, 500, 900, 0];
    for (fen, uci, value) in [
        // Undefended pawn, defended pawn, equal trade.
        ("1k1r4/1pp4p/p7/4p3/8/P5P1/1PP4P/2K1R3 w - - 0 1", "e1e5", 100),
        ("1k1r3q/1ppn3p/p4b2/4p3/8/P2N2P1/1PP1R1BP/2K1Q3 w - - 0 1", "d3e5", -200),
        ("4k3/8/4p3/3p4/4P3/8/8/4K3 w - - 0 1", "e4d5", 0),
        // X-ray attackers join in behind each other.
        ("3rk3/3r4/8/3p4/8/8/3R4/3RK3 w - - 0 1", "d2d5", -400),
        ("3rk3/8/8/3p4/8/8/3R4/3RK3 w - - 0 1", "d2d5", 100),
        // En passant, promotion, and promotion into a recapture.
        ("4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1", "e5d6", 100),
        ("8/P3k3/8/8/8/8/8/4K3 w - - 0 1", "a7a8q", 800),
        ("1r2k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7a8q", -100),
        ("1r2k3/P7/8/8/8/8/8/4K3 w - - 0 1", "a7b8q", 1300),
        // A pinned defender cannot recapture, a king may only if safe.
        ("4k3/4r3/8/3p4/8/8/8/3RR1K1 w - - 0 1", "d1d5", 100),
        ("8/8/3k4/3p4/8/8/8/3R2K1 w - - 0 1", "d1d5", -400),
        ("8/8/3k4/3p4/8/8/3R4/3R2K1 w - - 0 1", "d2d5", 100),
        // Quiet moves can lose material too.
        ("4k3/8/2p5/8/8/8/8/3QK3 w - - 0 1", "d1d5", -900),
        ("4k3/8/8/8/8/8/8/3QK3 w - - 0 1", "d1d5", 0),
    ] {
        let p = pos(fen);
        let mv = p.parse_uci(uci).unwrap();
        assert!(p.see_ge(mv, value, &VALUES), "{uci} in {fen} should win {value}");
        assert!(!p.see_ge(mv, value + 1, &VALUES), "{uci} in {fen} should not beat {value}");
    }
}

/// Compares the fast exchange evaluation with a plain recursive one that plays
/// the captures out on the board.
#[test]
fn static_exchange_matches_playing_it_out() {
    const VALUES: [i32; 6] = [100, 300, 300, 500, 900, 0];

    fn best_recapture(p: &Position, to: Square) -> i32 {
        let least = p
            .legal_moves()
            .iter()
            .copied()
            .filter(|m| m.to() == to && m.is_capture() && !m.is_en_passant())
            .filter(|m| m.promoted().is_none_or(|k| k == PieceType::Queen))
            .min_by_key(|m| p.piece_at(m.from()).unwrap().kind());
        let Some(mv) = least else { return 0 };
        let gain = VALUES[p.piece_at(to).unwrap().kind().idx()];
        (gain - best_recapture(&p.after(mv), to)).max(0)
    }

    let (mut same, mut total) = (0, 0);
    for fen in TRICKY {
        visit(&pos(fen), 2, &mut |p| {
            for mv in p.legal_moves().iter().filter(|m| !m.is_promotion() && !m.is_castle()) {
                let gain = match p.piece_at(mv.to()) {
                    Some(victim) => VALUES[victim.kind().idx()],
                    None if mv.is_en_passant() => 100,
                    None => 0,
                };
                let exact = gain - best_recapture(&p.after(*mv), mv.to());
                total += 1;
                same +=
                    u32::from(p.see_ge(*mv, exact, &VALUES) && !p.see_ge(*mv, exact + 1, &VALUES));
            }
        });
    }
    // The two differ legitimately: legal moves know about checks elsewhere and
    // promotions during the exchange. They must agree almost always.
    let agreement = f64::from(same) / f64::from(total);
    assert!(agreement > 0.97, "only {:.2}% of {total} agree", agreement * 100.0);
}
