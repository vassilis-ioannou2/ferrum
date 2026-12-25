//! Clicks, drags, types and pastes at random, and makes sure that nothing breaks.
//!
//! `FERRUM_MONKEY=<seed>,<steps>` tries something new or goes on for longer.

use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::Harness;
use ferrum_app::FerrumApp;
use ferrum_app::analysis::Report;
use ferrum_app::autosave::Autosave;
use ferrum_app::session::Session;
use ferrum_app::settings::{EngineSide, Power, Settings, Sides, Thinking};
use ferrum_core::{Game, NodeId, pgn};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

const TEXTS: [&str; 15] = [
    "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
    "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "n1n5/PPPk4/8/8/8/8/4Kppp/5N1N b - - 0 1",
    "7k/5Q2/8/8/8/8/8/K7 w - - 99 80",
    "8/8/8/8/8/8/8/8 w - - 0 1",
    "KKKKKKKK/8/8/8/8/8/8/kkkkkkkk b - - 0 1",
    "QQQQQQQQ/QQQQQQQQ/QQQQQQQQ/8/8/8/k7/6K1 b - - 0 1",
    "8/8/8/8/8/8/8 w",
    "1. e4 e5 2. Nf3 (2. f4 exf4) 2... Nc6 3. Bb5 a6 *",
    "[SetUp \"1\"]\n[FEN \"4k3/P7/8/8/8/8/8/4K3 w - - 0 1\"]\n\n1. a8=Q+ Kd7 1/2-1/2",
    "1. e4 e5 2. Ke3 *",
    "7k/8/8/8/8/8/R7/K7 b - - 57 80",
    "[White \"A\"]\n\n1. e4 {[%eval 0.3] [%clk 0:05:00]} e5 {Good.} 2. Qh5 Nc6 3. Bc4 Nf6 4. Qxf7# 1-0",
    "[White \"A\"]\n\n1. d4 d5 1-0\n\n[White \"B\"]\n\n1. c4 e5 2. Nc3 0-1\n",
    "nonsense \u{1F600} \0",
];

const KEYS: [Key; 14] = [
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::Space,
    Key::A,
    Key::E,
    Key::F,
    Key::Escape,
    Key::Enter,
    Key::Tab,
    Key::Home,
    Key::End,
    Key::Delete,
];

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

/// All positions of the game in order.
fn boards(game: &Game) -> Vec<String> {
    let end = game.line_end(Game::ROOT);
    game.path(end).into_iter().map(|id| game.node(id).setup.to_fen()).collect()
}

/// Everything on display has to be about the position on the board.
fn check_display(app: &FerrumApp) {
    let about_this = |report: &Report| Ok(report.pos) == app.session.position();
    assert!(app.report().is_none_or(about_this), "the analysis is about another position");
    let game = app.session.game();
    let all = game.reachable();
    for (id, judgement) in &app.review().judgements {
        assert!(all.contains(id), "the review is about another game");
        let before = game.position(game.parent(*id).unwrap()).unwrap();
        assert!(judgement.better.is_none_or(|mv| before.is_legal(mv)), "it recommends nonsense");
    }
}

fn check(session: &mut Session, thorough: bool) {
    let game = session.game();
    let all: Vec<NodeId> = game.reachable();
    assert!(all.iter().all(|id| game.node(*id).children.len() <= 1), "not a straight line");
    assert!(all.contains(&session.current()), "the current position is not part of the game");
    if !thorough || session.is_editing() {
        return;
    }
    // What is remembered for the next start is the same game.
    let mut copy = Session::default();
    assert!(Autosave::new(session, &[]).restore(&mut copy));
    assert_eq!(boards(copy.game()), boards(game));
    assert_eq!(copy.setup(), session.setup());
    // What is copied can be pasted.
    let text = pgn::write(game, game.segment_start(session.current()));
    let games = pgn::split(&text);
    let parsed = games[0].parse().unwrap();
    assert!(parsed.error.is_none(), "{:?}\n{text}", parsed.error);
    // Undo and redo lead back to the same place.
    let before = (boards(game), session.setup().clone());
    let mut steps = 0;
    while steps < 12 && session.undo() {
        steps += 1;
    }
    for _ in 0..steps {
        assert!(session.redo());
    }
    assert_eq!(before, (boards(session.game()), session.setup().clone()));
}

fn play(seed: u64, steps: usize) {
    let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let sizes = [vec2(1240.0, 860.0), vec2(860.0, 600.0), vec2(1536.0, 830.0)];
    let size = sizes[random.below(3)];
    let settings = Settings {
        power: Power::Custom,
        threads: 1,
        hash_mb: 1,
        review: random.below(2) == 0,
        brilliant: random.below(2) == 0,
        ..Settings::default()
    };
    let mut ui: Harness<'static, FerrumApp> = Harness::builder()
        .with_size(size)
        .with_max_steps(60)
        .build_eframe(|cc| FerrumApp::with_settings(&cc.egui_ctx, settings));
    ui.run_steps(3);
    let mut done = Vec::new();
    for step in 0..steps {
        let board = ui.state().board_rect().unwrap();
        let anywhere = |random: &mut Random| -> Pos2 {
            if random.below(3) > 0 {
                let (x, y) = (random.below(8) as f32 + 0.5, random.below(8) as f32 + 0.5);
                board.min + vec2(x, y) * board.width() / 8.0
            } else {
                pos2(random.below(size.x as usize) as f32, random.below(size.y as usize) as f32)
            }
        };
        let command = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
        let what = random.below(100);
        let button = |ui: &Harness<'static, FerrumApp>, pos, button, pressed| {
            ui.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        };
        let described = match what {
            0..45 => {
                let (from, to) = (anywhere(&mut random), anywhere(&mut random));
                ui.hover_at(from);
                ui.step();
                button(&ui, from, PointerButton::Primary, true);
                ui.step();
                ui.hover_at(to);
                ui.step();
                button(&ui, to, PointerButton::Primary, false);
                format!("drag {from:?} {to:?}")
            }
            45..70 => {
                let pos = anywhere(&mut random);
                let which =
                    [PointerButton::Primary, PointerButton::Primary, PointerButton::Secondary]
                        [random.below(3)];
                ui.hover_at(pos);
                ui.step();
                button(&ui, pos, which, true);
                button(&ui, pos, which, false);
                format!("click {pos:?} {which:?}")
            }
            70..84 => {
                let key = KEYS[random.below(KEYS.len())];
                ui.key_press(key);
                format!("{key:?}")
            }
            84..92 => {
                let key = [Key::Z, Key::Z, Key::Y, Key::N][random.below(4)];
                ui.key_press_modifiers(command, key);
                format!("ctrl {key:?}")
            }
            92..96 => {
                let text = TEXTS[random.below(TEXTS.len())];
                ui.event(Event::Paste(text.into()));
                format!("paste {text}")
            }
            _ => {
                let settings = &mut ui.state_mut().settings;
                settings.review = random.below(3) > 0;
                settings.auto_respond = random.below(3) > 0;
                *settings.shown_now_mut() =
                    Sides { white: random.below(2) == 0, black: random.below(2) == 0 };
                settings.engine_side =
                    [EngineSide::White, EngineSide::Black, EngineSide::Both][random.below(3)];
                settings.thinking = [Thinking::Fixed, Thinking::UntilSure][random.below(2)];
                format!("engine {:?} {}", settings.engine_side, settings.auto_respond)
            }
        };
        done.push(described);
        let result = catch_unwind(AssertUnwindSafe(|| {
            // Whatever has been clicked in the settings, this is only a test.
            let settings = &mut ui.state_mut().settings;
            (settings.power, settings.threads, settings.hash_mb) = (Power::Custom, 1, 1);
            (settings.move_seconds, settings.longest_seconds) = (0.1, 1.0);
            for _ in 0..2 {
                ui.step();
                check_display(ui.state());
            }
            if step % 16 == 0 {
                std::thread::sleep(std::time::Duration::from_millis(random.below(150) as u64));
                ui.step();
                check_display(ui.state());
            }
            let app = ui.state_mut();
            check(&mut app.session, step % 16 == 0);
        }));
        if let Err(problem) = result {
            let recent = &done[done.len().saturating_sub(12)..];
            eprintln!("seed {seed}, step {step}:\n{}", recent.join("\n"));
            resume_unwind(problem);
        }
    }
}

#[test]
fn nothing_breaks_no_matter_what_one_does() {
    let wanted = std::env::var("FERRUM_MONKEY").unwrap_or("1,300".into());
    let (seed, steps) = wanted.split_once(',').unwrap();
    let (seed, steps) = (seed.parse::<u64>().unwrap(), steps.parse().unwrap());
    std::thread::scope(|scope| {
        for seed in seed..seed + 4 {
            scope.spawn(move || play(seed, steps));
        }
    });
}
