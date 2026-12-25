//! Drives the real application through simulated mouse and keyboard input.
//!
//! Set `FERRUM_SCREENSHOTS=<folder>` to also render what the tests see. That
//! needs a graphics driver, and as Vulkan does not like many devices being
//! created at the same time, it should be combined with `--test-threads=1`.

use eframe::egui::{
    Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, Rect, Role,
    TouchPhase, Vec2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ferrum_app::FerrumApp;
use ferrum_app::analysis::Status;
use ferrum_app::review::Verdict;
use ferrum_app::settings::{EngineSide, Power, Settings, Sides, Storage, Thinking};
use ferrum_app::sound::Sound;
use ferrum_core::{Color, Piece, Setup, Square};
use ferrum_engine::Score;
use std::time::{Duration, Instant};

type Ui = Harness<'static, FerrumApp>;

fn launch_with(settings: Settings) -> Ui {
    let mut ui = Harness::builder()
        .with_size(vec2(1240.0, 860.0))
        .with_max_steps(60)
        .build_eframe(|cc| FerrumApp::with_settings(&cc.egui_ctx, settings));
    ui.run_steps(3);
    ui
}

/// Small enough to run many tests at once.
fn modest() -> Settings {
    Settings { power: Power::Custom, threads: 1, hash_mb: 16, ..Settings::default() }
}

/// The application without automatic analysis.
fn launch() -> Ui {
    launch_with(Settings { auto_analysis: false, ..modest() })
}

/// Runs the application until something has happened.
fn wait(ui: &mut Ui, what: &str, happened: impl Fn(&FerrumApp) -> bool) {
    let start = Instant::now();
    while !happened(ui.state()) {
        assert!(start.elapsed() < Duration::from_secs(30), "waited in vain until {what}");
        std::thread::sleep(Duration::from_millis(4));
        ui.step();
    }
    ui.run_steps(2);
}

/// Waits until the engine has recommendations for the position on the board.
fn wait_for_analysis(ui: &mut Ui) {
    wait(ui, "there is an analysis", |app| app.report().is_some_and(|r| r.depth >= 5));
    let app = ui.state();
    assert_eq!(app.report().unwrap().pos, app.session.position().unwrap());
}

/// Stops the analysis and lets its final report arrive.
fn stop(ui: &mut Ui) {
    press(ui, "Stop");
    assert_eq!(ui.state().engine_status(), Status::Stopped);
    // On a busy computer it can take a moment until the last report arrives.
    let start = Instant::now();
    let nodes = |ui: &Ui| ui.state().report().map(|r| r.nodes);
    let mut quiet = 0;
    while quiet < 3 {
        assert!(start.elapsed() < Duration::from_secs(30), "it does not stop");
        let before = nodes(ui);
        std::thread::sleep(Duration::from_millis(80));
        ui.run_steps(5);
        quiet = if nodes(ui) == before { quiet + 1 } else { 0 };
    }
}

fn best_move(ui: &Ui) -> String {
    ui.state().report().unwrap().best().unwrap().san.clone()
}

fn screenshot(ui: &mut Ui, name: &str) {
    if let Ok(folder) = std::env::var("FERRUM_SCREENSHOTS") {
        let image = ui.render().expect("rendering works");
        image.save(format!("{folder}/{name}.png")).expect("the folder is writable");
    }
}

fn sq(name: &str) -> Square {
    name.parse().unwrap()
}

/// Centre of a square on the screen.
fn at(ui: &Ui, name: &str) -> Pos2 {
    let square = sq(name);
    let rect = ui.state().board_rect().expect("the board has been drawn");
    let (mut col, mut row) = (square.file(), 7 - square.rank());
    if ui.state().settings.flipped {
        (col, row) = (7 - col, 7 - row);
    }
    rect.min + (vec2(col as f32, row as f32) + Vec2::splat(0.5)) * rect.width() / 8.0
}

fn button(ui: &Ui, pos: Pos2, button: PointerButton, pressed: bool) {
    ui.event(Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
}

fn click_at(ui: &mut Ui, pos: Pos2, which: PointerButton) {
    ui.hover_at(pos);
    ui.step();
    button(ui, pos, which, true);
    ui.step();
    button(ui, pos, which, false);
    ui.run_steps(2);
}

fn click(ui: &mut Ui, square: &str) {
    let pos = at(ui, square);
    click_at(ui, pos, PointerButton::Primary);
}

fn drag_between(ui: &mut Ui, from: Pos2, to: Pos2) {
    ui.hover_at(from);
    ui.step();
    button(ui, from, PointerButton::Primary, true);
    ui.step();
    for i in 1..=4 {
        ui.hover_at(from + (to - from) * (i as f32 / 4.0));
        ui.step();
    }
    button(ui, to, PointerButton::Primary, false);
    ui.run_steps(2);
}

fn drag(ui: &mut Ui, from: &str, to: &str) {
    let (from, to) = (at(ui, from), at(ui, to));
    drag_between(ui, from, to);
}

fn press(ui: &mut Ui, label: &str) {
    ui.get_by_label(label).click();
    ui.run_steps(3);
}

/// Clicks one of the two boxes that say whose best moves are shown.
fn tick(ui: &mut Ui, side: &str) {
    ui.get_by_role_and_label(Role::CheckBox, side).click();
    ui.run_steps(3);
}

fn piece(ui: &Ui, square: &str) -> Option<Piece> {
    ui.state().session.setup().get(sq(square))
}

fn fen(ui: &Ui) -> String {
    ui.state().session.setup().to_fen()
}

#[test]
fn a_restart_continues_where_the_user_left_off() {
    let folder = std::env::temp_dir().join(format!("ferrum-ui-test-{}", std::process::id()));
    let storage = Storage {
        settings: Some(folder.join("settings.json")),
        autosave: Some(folder.join("autosave.json")),
    };
    let settings =
        Settings { auto_respond: true, engine_side: EngineSide::White, review: true, ..modest() };
    settings.save(storage.settings.as_ref().unwrap()).unwrap();
    let start = || {
        let storage = storage.clone();
        let mut ui = Harness::builder()
            .with_size(vec2(1240.0, 860.0))
            .with_max_steps(60)
            .build_eframe(|cc| FerrumApp::new(&cc.egui_ctx, storage));
        ui.run_steps(3);
        ui
    };
    let mut ui = start();
    // Its settings are the same as before, but the engine does not play by itself until
    // it is told to.
    assert!(!ui.state().settings.auto_respond);
    assert_eq!(ui.state().settings.engine_side, EngineSide::White);
    drag(&mut ui, "e2", "e4");
    drag(&mut ui, "c7", "c5");
    wait(&mut ui, "both moves are judged", |app| app.review().judgements.len() == 2);
    let judged = ui.state().review().judgements.clone();
    ui.key_press(Key::ArrowLeft);
    ui.key_press(Key::F);
    // Everything is written about a second after the last change, so not even
    // a crash can do harm.
    ui.run_steps(90);
    let before = fen(&ui);
    drop(ui);

    let mut ui = start();
    assert_eq!(fen(&ui), before);
    assert!(ui.state().settings.flipped);
    // The review does not have to begin again either.
    assert_eq!(ui.state().review().judgements.len(), 2);
    assert_eq!(ui.state().review().judgements, judged);
    ui.key_press(Key::ArrowRight);
    ui.run_steps(2);
    assert_eq!(piece(&ui, "c5"), Some(Piece::BlackPawn));
    drop(ui);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn the_window_fits_and_is_remembered() {
    use eframe::egui::{ViewportCommand, ViewportId};
    let maximize = ViewportCommand::Maximized(true);
    for (screen, fits) in [([1920.0, 1080.0], true), ([1536.0, 864.0], false)] {
        let mut ui = Harness::builder()
            .with_size(vec2(1240.0, 860.0))
            .build_eframe(|cc| FerrumApp::with_settings(&cc.egui_ctx, modest()));
        let mut asked = false;
        for _ in 0..60 {
            let info = ui.input_mut().viewports.entry(ViewportId::ROOT).or_default();
            info.monitor_size = Some(screen.into());
            info.maximized = Some(false);
            ui.step();
            let output = &ui.output().viewport_output;
            asked |= output.values().any(|v| v.commands.contains(&maximize));
        }
        assert_eq!(asked, !fits, "{screen:?}");
        assert_eq!(ui.state().settings.window, [1240.0, 860.0]);
        // The normal size is still known after maximising.
        ui.set_size(screen.into());
        for _ in 0..60 {
            ui.input_mut().viewports.entry(ViewportId::ROOT).or_default().maximized = Some(true);
            ui.step();
        }
        assert!(ui.state().settings.maximized);
        assert_eq!(ui.state().settings.window, [1240.0, 860.0]);
    }
}

#[test]
fn the_board_dominates_the_window() {
    let mut ui = launch();
    let board = ui.state().board_rect().unwrap();
    assert!(board.width() > 650.0, "{board:?}");
    screenshot(&mut ui, "start");
}

#[test]
fn moves_by_clicking_and_by_dragging() {
    let mut ui = launch();
    click(&mut ui, "e2");
    screenshot(&mut ui, "selected");
    click(&mut ui, "e4");
    assert_eq!(piece(&ui, "e4"), Some(Piece::WhitePawn));
    assert_eq!(piece(&ui, "e2"), None);
    drag(&mut ui, "e7", "e5");
    drag(&mut ui, "g1", "f3");
    assert_eq!(fen(&ui), "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2");
    // An illegal drop does nothing.
    drag(&mut ui, "b8", "b5");
    assert_eq!(piece(&ui, "b8"), Some(Piece::BlackKnight));
}

#[test]
fn either_side_may_move_unless_the_engine_plays_one() {
    let mut ui = launch_with(Settings { move_seconds: 30.0, auto_analysis: false, ..modest() });
    drag(&mut ui, "e2", "e4");
    drag(&mut ui, "d2", "d4");
    assert_eq!(piece(&ui, "d4"), Some(Piece::WhitePawn));
    press(&mut ui, "Auto respond");
    assert!(ui.state().settings.auto_respond);
    drag(&mut ui, "g1", "f3");
    assert_eq!(piece(&ui, "f3"), None, "it is Black's turn");
    // Whoever knows better can also move for the engine while it thinks.
    drag(&mut ui, "g8", "f6");
    assert_eq!(piece(&ui, "f6"), Some(Piece::BlackKnight));
    assert_eq!(ui.state().session.setup().turn, Color::White);
}

#[test]
fn an_illegal_move_is_explained_once() {
    let mut ui = launch();
    drag(&mut ui, "e2", "e5");
    assert_eq!(piece(&ui, "e2"), Some(Piece::WhitePawn));
    assert!(ui.state().notice().unwrap().contains("Edit board"));
    press(&mut ui, "Copy FEN");
    drag(&mut ui, "e2", "e5");
    assert_eq!(ui.state().notice(), Some("FEN copied."));
}

#[test]
fn flipping_the_board_keeps_input_working() {
    let mut ui = launch();
    press(&mut ui, "Flip board");
    assert!(ui.state().settings.flipped);
    drag(&mut ui, "e2", "e4");
    assert_eq!(piece(&ui, "e4"), Some(Piece::WhitePawn));
    ui.key_press(Key::F);
    ui.run_steps(2);
    assert!(!ui.state().settings.flipped);
}

#[test]
fn promotion_asks_for_the_piece() {
    let mut ui = launch();
    let start = Setup::from_fen("3r3k/4P3/8/8/8/8/8/4K3 w - - 0 1").unwrap();
    ui.state_mut().session.load_setup(start);
    ui.run_steps(2);
    drag(&mut ui, "e7", "e8");
    assert_eq!(piece(&ui, "e8"), None, "nothing happens before a choice is made");
    screenshot(&mut ui, "promotion");
    // The menu lists queen, knight, rook, bishop downwards from the target.
    click(&mut ui, "e7");
    assert_eq!(piece(&ui, "e8"), Some(Piece::WhiteKnight));
}

#[test]
fn history_navigation_and_undo() {
    let mut ui = launch();
    for (from, to) in [("e2", "e4"), ("c7", "c5"), ("g1", "f3")] {
        drag(&mut ui, from, to);
    }
    let end = fen(&ui);
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    assert_eq!(piece(&ui, "g1"), Some(Piece::WhiteKnight));
    press(&mut ui, "First position");
    assert_eq!(ui.state().session.setup(), &Setup::standard());
    press(&mut ui, "Next move");
    assert_eq!(piece(&ui, "e4"), Some(Piece::WhitePawn));
    press(&mut ui, "Latest position");
    assert_eq!(fen(&ui), end);
    press(&mut ui, "c5");
    assert_eq!(piece(&ui, "c5"), Some(Piece::BlackPawn));
    assert_eq!(piece(&ui, "g1"), Some(Piece::WhiteKnight));
    // A different move here takes the place of the old one.
    drag(&mut ui, "b1", "c3");
    ui.get_by_label("Nc3");
    assert!(ui.query_by_label("Nf3").is_none());
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.run_steps(2);
    assert_eq!(piece(&ui, "c3"), None);
    ui.get_by_label("Nf3");
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    ui.run_steps(2);
    assert_eq!(piece(&ui, "c3"), Some(Piece::WhiteKnight));

    // After a slip, the move disappears as if it had never been played.
    drag(&mut ui, "h7", "h5");
    press(&mut ui, "Undo");
    assert_eq!(piece(&ui, "h7"), Some(Piece::BlackPawn));
    assert!(ui.query_by_label("h5").is_none());
    assert!(ui.state().session.is_at_end());
    press(&mut ui, "Redo");
    ui.get_by_label("h5");
    // Whoever only looks around does not change anything.
    press(&mut ui, "Previous move");
    ui.get_by_label("h5");
}

#[test]
fn the_wheel_goes_through_the_game() {
    let mut ui = launch();
    play_out(&mut ui, "e2e4 e7e5 g1f3 b8c6");
    let end = fen(&ui);
    let place = |ui: &Ui| ui.state().session.game().path(ui.state().session.current()).len() - 1;
    let scroll = |ui: &mut Ui, unit, y| {
        ui.event(Event::MouseWheel {
            unit,
            delta: vec2(0.0, y),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        });
        ui.run_steps(2);
    };
    let middle = ui.state().board_rect().unwrap().center();
    ui.hover_at(middle);
    ui.step();
    scroll(&mut ui, MouseWheelUnit::Line, 1.0);
    assert_eq!(place(&ui), 3);
    scroll(&mut ui, MouseWheelUnit::Line, 2.0);
    assert_eq!(place(&ui), 1);
    scroll(&mut ui, MouseWheelUnit::Line, -1.0);
    assert_eq!(place(&ui), 2);
    // A touchpad scrolls smoothly.
    for expected in [2, 2, 3, 3, 4] {
        scroll(&mut ui, MouseWheelUnit::Point, -20.0);
        assert_eq!(place(&ui), expected);
    }
    scroll(&mut ui, MouseWheelUnit::Line, -5.0);
    assert_eq!(fen(&ui), end, "nothing comes after the end");
    // It means something else everywhere else.
    ui.hover_at(ui.get_by_label("Auto respond").rect().center());
    ui.step();
    scroll(&mut ui, MouseWheelUnit::Line, 1.0);
    assert_eq!(fen(&ui), end);
}

#[test]
fn a_piece_can_be_put_back() {
    let mut ui = launch();
    let (from, to) = (at(&ui, "e2"), at(&ui, "e4"));
    let start = fen(&ui);
    ui.hover_at(from);
    ui.step();
    button(&ui, from, PointerButton::Primary, true);
    ui.step();
    ui.hover_at(to);
    ui.step();
    click_at(&mut ui, to, PointerButton::Secondary);
    button(&ui, to, PointerButton::Primary, false);
    ui.run_steps(2);
    assert_eq!(fen(&ui), start);
    // After a click, the escape key does it.
    click(&mut ui, "e2");
    ui.key_press(Key::Escape);
    ui.run_steps(2);
    click(&mut ui, "e4");
    assert_eq!(fen(&ui), start);
    assert_eq!(ui.state().notice(), None, "that was not a move");
    drag(&mut ui, "e2", "e4");
    assert_ne!(fen(&ui), start);
}

#[test]
fn undo_takes_back_the_reply_as_well() {
    let mut ui = launch_with(Settings { auto_respond: true, move_seconds: 0.1, ..modest() });
    let moves = |app: &FerrumApp| app.session.game().reachable().len() - 1;
    for (i, (from, to)) in [("e2", "e4"), ("h2", "h3")].into_iter().enumerate() {
        drag(&mut ui, from, to);
        wait(&mut ui, "Black answers", |app| moves(app) == 2 * i + 2);
    }
    press(&mut ui, "Undo");
    assert_eq!(moves(ui.state()), 2);
    assert_eq!(piece(&ui, "h2"), Some(Piece::WhitePawn));
    assert_eq!(ui.state().session.setup().turn, Color::White);
    press(&mut ui, "Redo");
    assert_eq!(moves(ui.state()), 4);
    // Undoing a reset only brings the game back.
    press(&mut ui, "Reset");
    assert_eq!(moves(ui.state()), 0);
    press(&mut ui, "Undo");
    assert_eq!(moves(ui.state()), 4);
}

#[test]
fn undo_does_not_go_back_to_the_game_before() {
    let settings = Settings { auto_analysis: false, engine_side: EngineSide::White, ..modest() };
    let mut ui = launch_with(Settings { move_seconds: 0.1, ..settings });
    drag(&mut ui, "e2", "e4");
    drag(&mut ui, "e7", "e5");
    press(&mut ui, "Reset");
    let start = fen(&ui);
    ui.state_mut().settings.auto_respond = true;
    wait(&mut ui, "the engine has moved", |app| app.session.game().reachable().len() == 2);
    // There is no move of the user's to take back together with this one.
    press(&mut ui, "Undo");
    assert_eq!(ui.state().session.game().node(ferrum_core::Game::ROOT).setup.to_fen(), start);
    assert!(ui.state().session.game().reachable().len() <= 2, "{}", fen(&ui));

    // A game that was pasted is not a move either.
    ui.state_mut().settings.auto_respond = false;
    ui.run_steps(2);
    press(&mut ui, "Reset");
    drag(&mut ui, "d2", "d4");
    drag(&mut ui, "d7", "d5");
    let before = fen(&ui);
    let ctx = ui.ctx.clone();
    ui.state_mut().load_text(&ctx, "1. e4 e5 2. Nf3 Nc6 3. Bb5 *");
    ui.run_steps(2);
    ui.state_mut().settings.auto_respond = true;
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.step();
    assert_eq!(fen(&ui), before);
}

#[test]
fn the_current_move_stays_in_view() {
    let mut ui = launch();
    let moves: Vec<String> =
        (0..60).map(|i| format!("{}. {}", i + 1, ["Nf3 Nf6", "Ng1 Ng8"][i % 2])).collect();
    ui.event(Event::Paste(format!("[White \"A\"]\n\n{} 61. a3 *", moves.join(" "))));
    ui.run_steps(30);
    let list = |ui: &Ui, height: f32| {
        let rect = ui.get_by_label("a3").rect();
        // Below the other panels.
        rect.top() > 340.0 && rect.bottom() < height - 8.0
    };
    assert!(list(&ui, 860.0));
    // There is much less space all of a sudden.
    ui.set_size(vec2(1240.0, 640.0));
    ui.run_steps(30);
    assert!(list(&ui, 640.0), "{:?}", ui.get_by_label("a3").rect());
    ui.key_press(Key::Home);
    ui.run_steps(30);
    assert!(!list(&ui, 640.0));
}

#[test]
fn free_editing() {
    let mut ui = launch();
    press(&mut ui, "Edit board");
    assert!(ui.state().session.is_editing());
    // Any piece to any square, regardless of the rules.
    drag(&mut ui, "a1", "e5");
    assert_eq!(piece(&ui, "e5"), Some(Piece::WhiteRook));
    drag(&mut ui, "e8", "c4");
    assert_eq!(piece(&ui, "c4"), Some(Piece::BlackKing));
    // From the palette, by dragging and by painting.
    let queen = ui.get_by_label("White queen").rect().center();
    let target = at(&ui, "a5");
    drag_between(&mut ui, queen, target);
    assert_eq!(piece(&ui, "a5"), Some(Piece::WhiteQueen));
    press(&mut ui, "White queen");
    click(&mut ui, "h5");
    click(&mut ui, "h4");
    assert_eq!(piece(&ui, "h4"), Some(Piece::WhiteQueen));
    // Off the board, or with the right button, a piece disappears.
    let pos = at(&ui, "h4");
    click_at(&mut ui, pos, PointerButton::Secondary);
    assert_eq!(piece(&ui, "h4"), None);
    press(&mut ui, "Move pieces");
    let (from, outside) = (at(&ui, "d8"), ui.state().board_rect().unwrap().min - vec2(12.0, 12.0));
    drag_between(&mut ui, from, outside);
    assert_eq!(piece(&ui, "d8"), None);
    screenshot(&mut ui, "editor");

    press(&mut ui, "Clear board");
    assert_eq!(ui.state().session.setup(), &Setup::empty());
    screenshot(&mut ui, "editor-empty");
    press(&mut ui, "Starting position");
    assert_eq!(ui.state().session.setup(), &Setup::standard());
    ui.get_by_role_and_label(Role::RadioButton, "Black").click();
    ui.run_steps(3);
    assert_eq!(ui.state().session.setup().turn, Color::Black);
    // Emptying the board by mistake is no disaster.
    press(&mut ui, "Clear board");
    press(&mut ui, "Undo");
    assert_eq!(ui.state().session.setup().turn, Color::Black);
    assert_eq!(piece(&ui, "e1"), Some(Piece::WhiteKing));
    press(&mut ui, "Redo");
    assert_eq!(ui.state().session.setup(), &Setup::empty());
    press(&mut ui, "Discard changes");
    assert!(!ui.state().session.is_editing());
    assert_eq!(ui.state().session.setup(), &Setup::standard());
}

#[test]
fn invalid_positions_are_explained_and_kept() {
    let mut ui = launch();
    press(&mut ui, "Edit board");
    let pos = at(&ui, "e8");
    click_at(&mut ui, pos, PointerButton::Secondary);
    assert!(ui.query_by_label_contains("Black has no king").is_some());
    ui.get_all_by_label("Done").next().unwrap().click();
    ui.run_steps(3);
    assert!(!ui.state().session.is_editing());
    assert!(ui.query_by_label_contains("Black has no king").is_some());
    assert_eq!(piece(&ui, "e8"), None, "the edit is kept");
    screenshot(&mut ui, "invalid");
}

#[test]
fn pasting_and_bad_input() {
    let mut ui = launch();
    ui.event(Event::Paste(
        "r1bqkbnr/pppp1ppp/2n5/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R w KQkq - 2 3".into(),
    ));
    ui.run_steps(2);
    assert_eq!(piece(&ui, "c6"), Some(Piece::BlackKnight));
    let before = fen(&ui);
    ui.event(Event::Paste("r1bqkbnr/pppp1ppp/2n5/4p3 w".into()));
    ui.run_steps(2);
    assert!(ui.state().notice().unwrap().contains("8 ranks"));
    assert_eq!(fen(&ui), before, "a bad FEN changes nothing");
    ui.event(Event::Paste("https://example.org/game/abc123".into()));
    ui.run_steps(2);
    assert!(ui.state().notice().unwrap().contains("a link"));
    assert_eq!(fen(&ui), before);
    ui.event(Event::Paste("[White \"A\"]\n[Black \"B\"]\n\n1. d4 d5 2. c4 Kf9 *".into()));
    ui.run_steps(2);
    assert_eq!(piece(&ui, "c4"), Some(Piece::WhitePawn), "the readable part is loaded");
    assert!(ui.state().notice().unwrap().contains("Kf9"));
    screenshot(&mut ui, "partial-pgn");
}

#[test]
fn a_pasted_position_closes_the_promotion_menu() {
    let mut ui = launch();
    let ctx = ui.ctx.clone();
    ui.state_mut().load_text(&ctx, "8/P6k/8/8/8/8/8/K7 w - - 0 1");
    ui.run_steps(2);
    drag(&mut ui, "a7", "a8");
    // With the mark that Notepad writes.
    let fen_text = "7k/8/8/8/8/8/4Q3/4K3 w - - 0 1";
    assert!(ui.state_mut().load_text(&ctx, &format!("\u{feff}{fen_text}\r\n")));
    ui.run_steps(2);
    assert_eq!(fen(&ui), fen_text);
    // With the menu still open, the first click would only close it.
    click(&mut ui, "e2");
    click(&mut ui, "e4");
    assert_eq!(piece(&ui, "e4"), Some(Piece::WhiteQueen));
}

#[test]
fn a_mistyped_fen_can_be_corrected() {
    let mut ui = launch();
    press(&mut ui, "Edit board");
    drag(&mut ui, "a1", "a5");
    let before = fen(&ui);
    let enter = |ui: &mut Ui, text: &str| {
        ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
        ui.event(Event::Text(text.into()));
        ui.key_press(Key::Enter);
        ui.run_steps(3);
    };
    let shown = |ui: &Ui| ui.get_by_role(Role::TextInput).value().unwrap();
    assert_eq!(shown(&ui), before, "the text follows the board");
    ui.get_by_role(Role::TextInput).focus();
    ui.run_steps(2);
    enter(&mut ui, "8/8/8/4k3/8/8/4Q3/4X3 w - - 0 1");
    assert!(ui.state().notice().unwrap().contains("Invalid FEN"));
    assert_eq!(fen(&ui), before);
    assert_eq!(shown(&ui), "8/8/8/4k3/8/8/4Q3/4X3 w - - 0 1", "the text is still there");
    // It can be edited right away.
    enter(&mut ui, "8/8/8/4k3/8/8/4Q3/4K3 w - - 0 1");
    assert_eq!(fen(&ui), "8/8/8/4k3/8/8/4Q3/4K3 w - - 0 1");
    // Whoever gives up gets the position on the board back.
    ui.get_by_role(Role::TextInput).focus();
    ui.run_steps(2);
    ui.event(Event::Text("nonsense".into()));
    ui.key_press(Key::Escape);
    ui.run_steps(3);
    assert_eq!(shown(&ui), "8/8/8/4k3/8/8/4Q3/4K3 w - - 0 1");
    // And whoever goes on without pressing Enter still means what was typed.
    ui.get_by_role(Role::TextInput).focus();
    ui.run_steps(2);
    ui.key_press_modifiers(Modifiers::COMMAND, Key::A);
    ui.event(Event::Text("8/8/8/4k3/8/8/4R3/4K3 b - - 7 60".into()));
    ui.run_steps(2);
    press(&mut ui, "Done");
    assert!(!ui.state().session.is_editing());
    assert_eq!(fen(&ui), "8/8/8/4k3/8/8/4R3/4K3 b - - 7 60");
}

#[test]
fn the_editor_opens_and_closes_with_the_same_key() {
    let mut ui = launch();
    ui.key_press(Key::E);
    ui.run_steps(2);
    assert!(ui.state().session.is_editing());
    drag(&mut ui, "a1", "a5");
    ui.key_press(Key::E);
    ui.run_steps(2);
    assert!(!ui.state().session.is_editing());
    assert_eq!(piece(&ui, "a5"), Some(Piece::WhiteRook));
    // Starting again does not lose what is being edited either.
    ui.key_press(Key::E);
    ui.run_steps(2);
    drag(&mut ui, "h1", "h5");
    press(&mut ui, "Reset");
    assert_eq!(piece(&ui, "h5"), None);
    press(&mut ui, "Undo");
    assert_eq!(piece(&ui, "h5"), Some(Piece::WhiteRook));
}

#[test]
fn no_move_is_missing_from_the_list() {
    let mut ui = launch();
    // Black moves twice in a row, and later White does.
    for (from, to) in [("e2", "e4"), ("e7", "e5"), ("d7", "d5"), ("g1", "f3"), ("b1", "c3")] {
        drag(&mut ui, from, to);
    }
    for san in ["e4", "e5", "d5", "Nf3", "Nc3"] {
        assert_eq!(ui.query_all_by_label(san).count(), 1, "{san}");
    }
    let left = |san: &str| ui.get_by_label(san).rect().left();
    assert_eq!((left("e4"), left("e5")), (left("Nf3"), left("d5")), "in two straight columns");
    screenshot(&mut ui, "moves-out-of-turn");
}

#[test]
fn notes_of_chess_sites_for_programs_are_not_shown() {
    let mut ui = launch();
    ui.event(Event::Paste(
        "1. e4 { [%clk 0:03:00] } 1... c5 { [%eval 0.25] [%clk 0:02:59] } 2. Nf3 { A normal \
         move. [%clk 0:02:58] } 2... d6 *"
            .into(),
    ));
    ui.run_steps(3);
    screenshot(&mut ui, "clocks");
    assert!(ui.query_by_label_contains("%").is_none());
    ui.get_by_label("A normal move.");
    let middle = |ui: &Ui, san: &str| ui.get_by_label(san).rect().center().y;
    assert_eq!(middle(&ui, "e4"), middle(&ui, "c5"), "they stand in the same line");
    // They still belong to the game.
    let game = ui.state().session.game();
    let copied = ferrum_core::pgn::write(game, ferrum_core::Game::ROOT);
    assert_eq!(copied.matches("%clk").count(), 3, "{copied}");
}

#[test]
fn how_close_the_fifty_move_rule_is_matters() {
    let mut ui = launch_with(modest());
    let score = |ui: &Ui| ui.state().report().unwrap().best().unwrap().score;
    ui.event(Event::Paste("7k/8/8/8/8/8/R7/K7 w - - 0 1".into()));
    wait_for_analysis(&mut ui);
    assert!(score(&ui).expected_points() > 0.9);
    ui.event(Event::Paste("7k/8/8/8/8/8/R7/K7 w - - 99 80".into()));
    ui.run_steps(2);
    wait_for_analysis(&mut ui);
    assert_eq!(score(&ui), Score::Cp(0), "the next move ends the game");
}

#[test]
fn files_can_be_dropped_onto_the_window() {
    let folder = std::env::temp_dir().join(format!("ferrum-ui-files-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let mut ui = launch();
    let open = |ui: &mut Ui, name: &str, text: &str| {
        let path = folder.join(name);
        std::fs::write(&path, text).unwrap();
        let ctx = ui.ctx.clone();
        ui.state_mut().open_path(&ctx, &path);
        ui.run_steps(3);
    };
    open(&mut ui, "one.pgn", "[White \"A\"]\n\n1. e4 e5 *\n");
    assert_eq!(piece(&ui, "e5"), Some(Piece::BlackPawn));
    open(&mut ui, "many.pgn", "[White \"A\"]\n\n1. e4 *\n\n[White \"B\"]\n\n1. d4 *\n");
    screenshot(&mut ui, "game-picker");
    press(&mut ui, "2.  B - ?");
    assert_eq!(piece(&ui, "d4"), Some(Piece::WhitePawn));
    let ctx = ui.ctx.clone();
    ui.state_mut().open_path(&ctx, &folder);
    assert!(ui.state().notice().unwrap().contains("is a folder"));
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn settings_window() {
    // Even in the smallest window, everything can be seen without scrolling.
    let mut ui = launch();
    for (power, size) in [("Medium", vec2(860.0, 600.0)), ("Custom", vec2(860.0, 600.0))] {
        ui.set_size(size);
        ui.run_steps(3);
        press(&mut ui, "Settings");
        ui.get_by_role_and_label(Role::RadioButton, power).click();
        ui.run_steps(5);
        let window = Rect::from_min_size(Pos2::ZERO, size);
        let mut labels = vec![
            "Close",
            "Walnut",
            "Steel",
            "Modern",
            "Spatial",
            "Letters and numbers at the edge",
            "Pieces glide to their squares",
            "Sound on",
            "No limit",
            "Analyse every position automatically",
            "Restore defaults",
        ];
        if power == "Custom" {
            labels.extend(["Threads", "Memory", "Depth"]);
            assert_eq!(ui.query_all_by_label("Depth").count(), 1);
            // The values can also be typed, in the way they are shown.
            for text in ["64 MB", ""] {
                let values = ui.get_all_by_role(Role::SpinButton).map(|value| value.rect());
                let memory = values.collect::<Vec<_>>()[1].center();
                click_at(&mut ui, memory, PointerButton::Primary);
                ui.event(Event::Text(text.into()));
                ui.key_press(Key::Enter);
                ui.run_steps(2);
                assert_eq!(ui.state().settings.hash_mb, 64, "{text}");
            }
        }
        for label in labels {
            let rect = ui.get_by_label(label).rect();
            assert!(window.shrink(8.0).contains_rect(rect), "{label} with {power}: {rect:?}");
        }
        screenshot(&mut ui, &format!("settings-{power}"));
        press(&mut ui, "Close");
    }
    ui.set_size(vec2(1240.0, 860.0));
    ui.run_steps(3);
    press(&mut ui, "Settings");
    press(&mut ui, "Walnut");
    press(&mut ui, "Modern");
    ui.get_by_role_and_label(Role::RadioButton, "Low").click();
    ui.run_steps(2);
    let settings = ui.state().settings.clone();
    assert_eq!(settings.power, Power::Low);
    assert!(ui.query_by_label_contains("processor").is_some(), "it says what that means");
    press(&mut ui, "Close");
    ui.run_steps(5);
    screenshot(&mut ui, "walnut-modern");
    assert!(ui.query_by_label("Sound on").is_none(), "the window is closed");

    // Defaults change the looks, but not the game.
    ui.state_mut().settings.engine_side = EngineSide::White;
    ui.state_mut().settings.flipped = true;
    press(&mut ui, "Settings");
    press(&mut ui, "Restore defaults");
    let expected = Settings {
        engine_side: EngineSide::White,
        flipped: true,
        window: ui.state().settings.window,
        ..Settings::default()
    };
    assert_eq!(ui.state().settings, expected);
}

// ----- sounds and the end of a game ----------------------------------------

/// Plays the last move of a game that takes the given position.
fn finish_game(ui: &mut Ui, start: &str, from: &str, to: &str) {
    ui.state_mut().session.load_setup(Setup::from_fen(start).unwrap());
    ui.run_steps(2);
    drag(ui, from, to);
    assert!(ui.state().session.outcome().is_some());
}

/// Time passes in the application.
fn pass(ui: &mut Ui, seconds: f32) {
    let steps = (seconds * 60.0) as usize;
    ui.run_steps(steps.max(1));
}

#[test]
fn every_kind_of_move_has_its_sound() {
    let mut ui = launch();
    let heard = |ui: &Ui| ui.state().last_sound();
    assert_eq!(heard(&ui), None);
    let start = "r3k2r/pppq1ppp/2n5/3pp3/3PP3/2N5/PPPQ1PPP/R3K2R w KQkq - 0 1";
    ui.state_mut().session.load_setup(Setup::from_fen(start).unwrap());
    ui.run_steps(2);
    drag(&mut ui, "a2", "a3");
    assert_eq!(heard(&ui), Some(Sound::Move));
    drag(&mut ui, "e5", "d4");
    assert_eq!(heard(&ui), Some(Sound::Capture));
    drag(&mut ui, "e1", "g1");
    assert_eq!(heard(&ui), Some(Sound::Castle));
    drag(&mut ui, "a7", "a6");
    drag(&mut ui, "e4", "d5");
    drag(&mut ui, "f1", "e1");
    assert_eq!(heard(&ui), Some(Sound::Check));
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    assert_eq!(heard(&ui), Some(Sound::Move));
    press(&mut ui, "Reset");
    assert_eq!(heard(&ui), Some(Sound::Start));

    // It can be switched off.
    press(&mut ui, "Settings");
    press(&mut ui, "Sound on");
    press(&mut ui, "Close");
    drag(&mut ui, "e2", "e4");
    assert_eq!(heard(&ui), Some(Sound::Start), "nothing new");
    // Switched on again, it can be heard at once.
    press(&mut ui, "Settings");
    press(&mut ui, "Sound on");
    assert_eq!(heard(&ui), Some(Sound::Move));
}

#[test]
fn checkmate_cannot_be_overlooked() {
    let mut ui = launch();
    for (from, to) in [("f2", "f3"), ("e7", "e5"), ("g2", "g4"), ("d8", "h4")] {
        drag(&mut ui, from, to);
    }
    assert_eq!(ui.state().last_sound(), Some(Sound::Win));
    pass(&mut ui, 1.5);
    assert!(ui.query_by_label("Checkmate - Black wins").is_some(), "in the box of the engine");
    assert!(ui.query_by_label("Checkmate").is_some(), "below the board");
    screenshot(&mut ui, "checkmate");
    // Nothing is in the way of what the user may want to do next.
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    assert!(ui.query_by_label("Checkmate").is_none());
    drag(&mut ui, "d8", "g5");
    assert_eq!(piece(&ui, "g5"), Some(Piece::BlackQueen));
}

#[test]
fn draws_are_explained() {
    let mut ui = launch();
    finish_game(&mut ui, "k7/2Q5/8/8/8/8/8/K7 w - - 0 1", "c7", "b6");
    assert_eq!(ui.state().last_sound(), Some(Sound::Draw));
    pass(&mut ui, 1.5);
    assert!(ui.query_by_label("Draw").is_some(), "below the board");
    assert!(ui.query_by_label("Stalemate - draw").is_some(), "in the box of the engine");
    screenshot(&mut ui, "stalemate");
}

#[test]
fn winning_and_losing() {
    let settings = Settings { auto_respond: true, move_seconds: 0.1, ..modest() };
    // The user has White and mates.
    let mut ui = launch_with(settings.clone());
    finish_game(&mut ui, "6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", "a1", "a8");
    assert_eq!(ui.state().last_sound(), Some(Sound::Win));
    // The engine has White and mates. If the user sits on the other side of the
    // board, that is a defeat. If not, the engine was playing for them.
    for (flipped, sound) in [(true, Sound::Loss), (false, Sound::Win)] {
        let settings = Settings { engine_side: EngineSide::White, flipped, ..settings.clone() };
        let mut ui = launch_with(settings);
        let start = Setup::from_fen("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1").unwrap();
        ui.state_mut().session.load_setup(start);
        wait(&mut ui, "the engine mates", |app| app.session.outcome().is_some());
        assert_eq!(ui.state().last_sound(), Some(sound));
        pass(&mut ui, 1.5);
        screenshot(&mut ui, &format!("mated-{flipped}"));
    }
}

// ----- engine --------------------------------------------------------------

#[test]
fn every_displayed_position_is_analysed() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    assert_eq!(ui.state().report().unwrap().candidates.len(), 3);
    assert_eq!(ui.state().engine_status(), Status::Running);
    wait(&mut ui, "it gets deeper", |app| app.report().is_some_and(|r| r.depth >= 12));
    screenshot(&mut ui, "analysis");

    // Playing a move, going back, pasting and editing all lead to a new
    // analysis. `wait_for_analysis` checks that it is about the right position.
    drag(&mut ui, "e2", "e4");
    wait_for_analysis(&mut ui);
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    wait_for_analysis(&mut ui);
    ui.event(Event::Paste("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1".into()));
    ui.run_steps(2);
    wait_for_analysis(&mut ui);
    assert_eq!(best_move(&ui), "Ra8#");
    assert_eq!(ui.state().report().unwrap().best().unwrap().score, Score::Mate(1));
    screenshot(&mut ui, "mate");
    press(&mut ui, "Edit board");
    drag(&mut ui, "a1", "b1");
    ui.get_all_by_label("Done").next().unwrap().click();
    ui.run_steps(3);
    wait_for_analysis(&mut ui);
    assert_eq!(best_move(&ui), "Rb8#");
}

#[test]
fn positions_that_cannot_be_analysed_are_left_alone() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    press(&mut ui, "Edit board");
    let king = at(&ui, "e8");
    click_at(&mut ui, king, PointerButton::Secondary);
    ui.run_steps(3);
    assert!(ui.state().report().is_none());
    assert_eq!(ui.state().engine_status(), Status::Idle);
    // Repaired, it is analysed again.
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.run_steps(2);
    wait_for_analysis(&mut ui);
    // The key for the best move does not work here, as the button is not shown.
    ui.key_press(Key::Space);
    ui.run_steps(2);
    assert!(ui.state().session.is_editing());
    press(&mut ui, "Discard changes");
    wait_for_analysis(&mut ui);
    let before = fen(&ui);
    ui.key_press(Key::Space);
    ui.run_steps(2);
    assert_ne!(fen(&ui), before);
}

#[test]
fn starting_and_stopping_the_analysis() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    stop(&mut ui);
    let nodes = ui.state().report().unwrap().nodes;
    std::thread::sleep(Duration::from_millis(200));
    ui.run_steps(5);
    assert_eq!(ui.state().report().unwrap().nodes, nodes, "it really stopped");
    press(&mut ui, "Continue");
    assert_eq!(ui.state().engine_status(), Status::Running);
    wait_for_analysis(&mut ui);

    // Without automatic analysis it runs only on request.
    ui.state_mut().settings.auto_analysis = false;
    drag(&mut ui, "d2", "d4");
    ui.run_steps(3);
    assert_eq!(ui.state().engine_status(), Status::Idle);
    assert!(ui.state().report().is_none());
    press(&mut ui, "Start");
    wait_for_analysis(&mut ui);
}

#[test]
fn the_best_move_is_played_on_request_only() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    let before = fen(&ui);
    std::thread::sleep(Duration::from_millis(100));
    ui.run_steps(10);
    assert_eq!(fen(&ui), before, "recommendations are never executed by themselves");

    stop(&mut ui);
    let best = best_move(&ui);
    press(&mut ui, "Play Best Move");
    assert_ne!(fen(&ui), before);
    assert!(ui.query_by_label(&best).is_some(), "{best} is part of the history");
    wait_for_analysis(&mut ui);

    // The candidate moves can be played, too.
    stop(&mut ui);
    let second = ui.state().report().unwrap().candidates[1].san.clone();
    let label = format!("Play {second}");
    press(&mut ui, &label);
    assert!(ui.query_by_label(&second).is_some());
    // The pointer is still there, but nobody has pointed at any of the replies.
    wait_for_analysis(&mut ui);
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 0)));
    let second = ui.state().report().unwrap().candidates[1].san.clone();
    let row = ui.get_by_label(&format!("Play {second}")).rect().center();
    ui.hover_at(row + vec2(3.0, 0.0));
    ui.run_steps(3);
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 1)));
}

#[test]
fn play_best_move_works_without_a_running_analysis() {
    let settings = Settings { auto_analysis: false, move_seconds: 0.1, ..modest() };
    let mut ui = launch_with(settings);
    let before = fen(&ui);
    assert!(ui.state().report().is_none());
    press(&mut ui, "Play Best Move");
    wait(&mut ui, "a move was played", |app| app.session.setup().to_fen() != before);
    ui.run_steps(5);
    assert_eq!(ui.state().session.setup().turn, Color::Black, "just one move");
    assert_eq!(ui.state().engine_status(), Status::Idle);
}

/// From and to square of the arrow on the board.
fn arrow(ui: &Ui) -> Option<(Square, Square)> {
    ui.state().arrow().map(|a| (a.from, a.to))
}

fn squares_of_candidate(ui: &Ui, index: usize) -> (Square, Square) {
    let mv = ui.state().report().unwrap().candidates[index].mv;
    (mv.from(), mv.to())
}

#[test]
fn one_arrow_shows_the_best_move() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    stop(&mut ui);
    assert_eq!(ui.state().report().unwrap().candidates.len(), 3, "the panel lists more");
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 0)));
    // Pointing at another candidate shows that one instead.
    let second = ui.state().report().unwrap().candidates[1].san.clone();
    let row = ui.get_by_label(&format!("Play {second}")).rect().center();
    ui.hover_at(row);
    ui.run_steps(3);
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 1)));
    screenshot(&mut ui, "preview");
    ui.hover_at(at(&ui, "e5"));
    ui.run_steps(3);
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 0)));
    // Who wants none can have that, too.
    ui.state_mut().settings.show_arrows = false;
    assert_eq!(arrow(&ui), None);
}

#[test]
fn auto_respond_can_be_prepared_and_then_starts_at_once() {
    let mut ui = launch_with(Settings { move_seconds: 0.1, ..modest() });
    wait_for_analysis(&mut ui);
    let before = fen(&ui);
    // Its settings are there before it is switched on, and changing them does not
    // make it play.
    ui.get_by_role_and_label(Role::RadioButton, "White").click();
    ui.run_steps(3);
    press(&mut ui, "Brilliant moves");
    press(&mut ui, "Brilliant moves");
    assert_eq!(ui.state().settings.engine_side, EngineSide::White);
    wait_for_analysis(&mut ui);
    // Not even a stopped analysis keeps it from playing once it is switched on.
    stop(&mut ui);
    assert_eq!(fen(&ui), before);
    press(&mut ui, "Auto respond");
    wait(&mut ui, "White moves", |app| app.session.setup().turn == Color::Black);
}

#[test]
fn the_engine_answers_by_itself() {
    let mut ui = launch_with(Settings { move_seconds: 0.1, ..modest() });
    wait_for_analysis(&mut ui);
    assert!(arrow(&ui).is_some());
    press(&mut ui, "Auto respond");
    wait(&mut ui, "the position is judged", |app| app.report().is_some());
    // It is the other side's turn: no arrow, no move and no key that plays one.
    assert!(ui.query_by_label("Waiting for White's move").is_some());
    assert_eq!(arrow(&ui), None);
    assert!(ui.query_by_label("Play Best Move").is_none());
    let best = best_move(&ui);
    assert!(ui.query_by_label(&format!("Play {best}")).is_none());
    ui.key_press(Key::Space);
    ui.key_press(Key::A);
    ui.run_steps(3);
    assert_eq!(ui.state().session.setup(), &Setup::standard());
    assert_eq!(arrow(&ui), None);
    screenshot(&mut ui, "waiting");

    drag(&mut ui, "e2", "e4");
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    assert_eq!(ui.state().session.setup().fullmove_number, 2);
    assert!(ui.query_by_label("Waiting for White's move").is_some());
    // The only arrow is the move that the engine has just made.
    let played = ui.state().session.last_move().unwrap();
    assert_eq!(arrow(&ui), Some((played.from(), played.to())));
    screenshot(&mut ui, "engine-answered");

    // It can play the other side as well. Who sits where is up to the user.
    ui.get_by_role_and_label(Role::RadioButton, "White").click();
    ui.run_steps(3);
    assert!(!ui.state().settings.flipped);
    wait(&mut ui, "White moves", |app| app.session.setup().turn == Color::Black);
    assert!(ui.query_by_label("Waiting for Black's move").is_some());
    // Switched off, everything is as before.
    press(&mut ui, "Auto respond");
    wait_for_analysis(&mut ui);
    assert!(ui.query_by_label("Waiting for Black's move").is_none());
    assert_eq!(ui.state().report().unwrap().candidates.len(), 3);
}

#[test]
fn the_best_moves_of_one_side_can_be_hidden() {
    let mut ui = launch_with(modest());
    wait_for_analysis(&mut ui);
    assert_eq!(ui.state().settings.shown_now(), Sides::BOTH);
    let below = |ui: &Ui| ui.get_by_label("Game review").rect().top();
    let height = below(&ui);
    tick(&mut ui, "Black");
    wait_for_analysis(&mut ui);
    assert!(arrow(&ui).is_some(), "it is White's turn");
    press(&mut ui, "Play Best Move");
    wait_for_analysis(&mut ui);
    ui.get_by_label("The best moves for Black are hidden");
    let best = best_move(&ui);
    assert!(ui.query_by_label(&format!("Play {best}")).is_none());
    assert_eq!(arrow(&ui), None);
    assert_eq!(below(&ui), height, "nothing jumps");
    screenshot(&mut ui, "one-side");
    // Whoever asks for the move gets it anyway.
    stop(&mut ui);
    let best = best_move(&ui);
    press(&mut ui, "Play Best Move");
    ui.get_by_label(&best);
    wait_for_analysis(&mut ui);
    assert!(arrow(&ui).is_some());
    // Without either of them, there is still an evaluation.
    tick(&mut ui, "White");
    wait_for_analysis(&mut ui);
    ui.get_by_label("The best moves for White are hidden");
    assert_eq!(arrow(&ui), None);
    assert_eq!(below(&ui), height);
    tick(&mut ui, "White");
    wait_for_analysis(&mut ui);
    assert_eq!(ui.state().report().unwrap().candidates.len(), 3);
}

#[test]
fn the_best_moves_can_be_shown_while_the_engine_plays() {
    let settings =
        Settings { auto_respond: true, move_seconds: 0.1, auto_analysis: false, ..modest() };
    let mut ui = launch_with(settings);
    ui.run_steps(5);
    assert_eq!(arrow(&ui), None);
    // Ticking the box is enough, even if nothing is analysed otherwise.
    tick(&mut ui, "White");
    let height = ui.get_by_label("Game review").rect().top();
    for number in 1..=2 {
        wait_for_analysis(&mut ui);
        assert_eq!(ui.state().session.setup().fullmove_number, number);
        assert_eq!(ui.state().session.setup().turn, Color::White, "it does not move for White");
        assert_eq!(ui.state().report().unwrap().candidates.len(), 3);
        assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 0)));
        let best = best_move(&ui);
        assert!(ui.query_by_label(&format!("Play {best}")).is_some());
        screenshot(&mut ui, &format!("shown-in-play-{number}"));
        // The answer to it still comes by itself.
        press(&mut ui, "Play Best Move");
        assert_eq!(ui.state().session.setup().turn, Color::Black);
        ui.get_by_label("The best moves for Black are hidden");
        assert_eq!(ui.get_by_label("Game review").rect().top(), height, "nothing jumps");
        wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    }
    let last_move = |ui: &Ui| ui.state().session.last_move().map(|mv| (mv.from(), mv.to()));
    tick(&mut ui, "White");
    ui.get_by_label("Waiting for White's move");
    assert_eq!(arrow(&ui), last_move(&ui));
    // Seeing what the engine thinks does not mean seeing what one could play oneself.
    tick(&mut ui, "Black");
    ui.get_by_label("The best moves for White are hidden");
    assert_eq!(arrow(&ui), last_move(&ui));
}

#[test]
fn auto_respond_has_its_own_choice_of_best_moves() {
    let mut ui = launch_with(Settings { auto_analysis: false, ..modest() });
    let shown = |ui: &Ui| ui.state().settings.shown_now();
    tick(&mut ui, "Black");
    let white = Sides { white: true, black: false };
    assert_eq!(shown(&ui), white);
    // Nobody wants to be told what to play against the engine without asking for it.
    press(&mut ui, "Auto respond");
    assert_eq!(shown(&ui), Sides::NONE);
    tick(&mut ui, "Black");
    let black = Sides { white: false, black: true };
    assert_eq!(shown(&ui), black);
    press(&mut ui, "Auto respond");
    assert_eq!(shown(&ui), white);
    press(&mut ui, "Auto respond");
    assert_eq!(shown(&ui), black);
}

#[test]
fn in_an_earlier_position_the_engine_plays_on_request_only() {
    let settings =
        Settings { auto_respond: true, move_seconds: 0.1, auto_analysis: false, ..modest() };
    let mut ui = launch_with(settings);
    assert_eq!(ui.state().engine_status(), Status::Idle);
    drag(&mut ui, "e2", "e4");
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    press(&mut ui, "Previous move");
    wait_for_analysis(&mut ui);
    assert_eq!(arrow(&ui), None, "nobody wants to see best moves");
    screenshot(&mut ui, "earlier-position");
    press(&mut ui, "Play Best Move");
    assert_eq!(ui.state().session.setup().turn, Color::White);
    ui.get_by_label("Waiting for White's move");
    // Who does want to see them only has to say so.
    press(&mut ui, "Previous move");
    tick(&mut ui, "Black");
    wait_for_analysis(&mut ui);
    assert_eq!(arrow(&ui), Some(squares_of_candidate(&ui, 0)));
    assert_eq!(ui.state().report().unwrap().candidates.len(), 3);
    tick(&mut ui, "Black");

    // If Black really played something else, that can be entered here.
    drag(&mut ui, "h7", "h6");
    assert_eq!(piece(&ui, "h6"), Some(Piece::BlackPawn));
    ui.get_by_label("Waiting for White's move");
    drag(&mut ui, "d2", "d4");
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    assert_eq!(ui.state().session.setup().fullmove_number, 3);
}

#[test]
fn it_can_think_until_it_is_sure() {
    let settings = Settings {
        auto_respond: true,
        thinking: Thinking::UntilSure,
        longest_seconds: 1.5,
        move_seconds: 60.0,
        ..modest()
    };
    let mut ui = launch_with(settings);
    drag(&mut ui, "e2", "e4");
    let start = Instant::now();
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    assert!(start.elapsed() < Duration::from_secs(3), "{:?}", start.elapsed());
}

#[test]
fn it_plays_brilliant_moves_if_asked_to() {
    // White gives the queen away for a smothered mate.
    let start = Setup::from_fen("r2r3k/6pp/7N/8/2Q5/8/6PP/6K1 w - - 0 1").unwrap();
    let settings = Settings {
        auto_respond: true,
        engine_side: EngineSide::White,
        move_seconds: 0.2,
        ..modest()
    };
    let mut ui = launch_with(settings);
    // Without the option it plays the same move, but makes nothing of it.
    ui.state_mut().session.load_setup(start.clone());
    wait(&mut ui, "White moves", |app| app.session.setup().turn == Color::Black);
    assert!(ui.query_by_label("Qg8+").is_some());
    assert_eq!(ui.state().last_sound(), Some(Sound::Check));

    // In an earlier position it shows what it would play, and a button plays it.
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    press(&mut ui, "Brilliant moves");
    assert!(ui.state().settings.brilliant);
    wait(&mut ui, "White has decided", |app| app.report().is_some_and(|r| r.is_brilliant()));
    press(&mut ui, "Play Best Move");
    assert!(ui.query_by_label("Qg8+!!").is_some());

    ui.state_mut().session.load_setup(start);
    assert!(!ui.state().session.is_brilliant());
    wait(&mut ui, "White moves", |app| app.session.setup().turn == Color::Black);
    assert!(ui.query_by_label("Qg8+!!").is_some());
    assert!(ui.state().session.is_brilliant());
    assert_eq!(ui.state().last_sound(), Some(Sound::Brilliant));
    pass(&mut ui, 0.5);
    screenshot(&mut ui, "brilliant");
}

#[test]
fn brilliant_moves_do_not_need_auto_respond() {
    let mut ui = launch_with(Settings { lines: 2, brilliant: true, ..modest() });
    // The queen has to be taken, and then it is mate.
    let smothered = Setup::from_fen("r2r3k/6pp/7N/8/2Q5/8/6PP/6K1 w - - 0 1").unwrap();
    ui.state_mut().session.load_setup(smothered);
    wait(&mut ui, "it is recommended", |app| app.report().is_some_and(|r| r.is_brilliant()));
    ui.run_steps(2);
    ui.get_by_label("Play Qg8+!!");
    assert_eq!(ui.state().arrow().unwrap().color, Verdict::Brilliant.color());
    screenshot(&mut ui, "brilliant-analysis");
    // It does not matter who plays it.
    drag(&mut ui, "c4", "g8");
    ui.get_by_label("Qg8+!!");
    assert_eq!(ui.state().last_sound(), Some(Sound::Brilliant));

    // Fischer leaves the queen behind, but White does not have to take it.
    let fischer = "r3r1k1/pp3pbp/1qp3p1/2B5/2BP2b1/Q1n2N2/P4PPP/3R1K1R b - - 3 17";
    ui.state_mut().session.load_setup(Setup::from_fen(fischer).unwrap());
    wait(&mut ui, "it knows the bait", |app| app.report().is_some_and(|r| r.sacrifice.is_some()));
    press(&mut ui, "Play Best Move");
    ui.get_by_label("Be6");
    assert_ne!(ui.state().last_sound(), Some(Sound::Brilliant));
    drag(&mut ui, "c5", "b6");
    ui.get_by_label("Be6!!");
    ui.get_by_label("Bxb6");
    assert_eq!(ui.state().last_sound(), Some(Sound::Brilliant));
}

/// Plays the moves of both sides, each given by its two squares.
fn play_out(ui: &mut Ui, moves: &str) {
    for mv in moves.split_whitespace() {
        drag(ui, &mv[..2], &mv[2..]);
    }
}

/// The verdicts on all moves of the line on display, in order.
fn verdicts(ui: &Ui) -> Vec<Option<Verdict>> {
    let review = ui.state().review();
    let verdict = |id| review.judgements.get(id).map(|judgement| judgement.verdict);
    review.line.iter().skip(1).map(|(id, _)| verdict(id)).collect()
}

#[test]
fn the_review_judges_every_move_live() {
    let mut ui = launch();
    play_out(&mut ui, "f2f3");
    assert!(verdicts(&ui).is_empty(), "nobody has asked for a review");
    press(&mut ui, "Game review");
    wait(&mut ui, "the first move is judged", |app| app.review().judgements.len() == 1);
    play_out(&mut ui, "e7e5 g2g4");
    wait(&mut ui, "all moves are judged", |app| app.review().judgements.len() == 3);
    assert_eq!(verdicts(&ui)[2], Some(Verdict::Blunder));
    ui.get_by_label("g4??");
    ui.get_by_label("Played g4 Blunder");
    screenshot(&mut ui, "review-blunder");
    // The pointer on the best move shows it on the board.
    assert_eq!(ui.state().arrow(), None);
    let best = ui.get_by_label_contains("Best move ").rect().center();
    ui.hover_at(best);
    ui.run_steps(2);
    assert_ne!(ui.state().arrow().expect("the better move").to, sq("g4"));
    screenshot(&mut ui, "review-better");
    ui.hover_at(Pos2::ZERO);
    ui.run_steps(2);
    assert_eq!(ui.state().arrow(), None);
    // Mate is always the best move, and there is nothing left to look at.
    play_out(&mut ui, "d8h4");
    wait(&mut ui, "the game is judged", |app| app.review().judgements.len() == 4);
    assert_eq!(verdicts(&ui)[3], Some(Verdict::Best));
    assert_eq!(ui.state().review().waiting, 0);
    let [white, black] = ui.state().review().accuracy.map(Option::unwrap);
    assert!(white < 60.0 && black > 80.0, "{white} {black}");
    screenshot(&mut ui, "review");

    // The graph leads to every position.
    let graph = ui.get_by_label("The course of the game").rect();
    click_at(&mut ui, graph.left_center() + vec2(2.0, 0.0), PointerButton::Primary);
    assert_eq!(ui.state().session.setup(), &Setup::standard());
    // Without the review, no marks are left.
    press(&mut ui, "Game review");
    assert!(ui.query_by_label("The course of the game").is_none());
    ui.get_by_label("g4");
}

#[test]
fn the_review_also_works_while_the_engine_plays() {
    let settings = Settings { auto_respond: true, move_seconds: 0.1, review: true, ..modest() };
    let mut ui = launch_with(settings);
    play_out(&mut ui, "g2g4");
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    wait(&mut ui, "both moves are judged", |app| app.review().judgements.len() == 2);
    let first = verdicts(&ui)[0].unwrap();
    assert!(!matches!(first, Verdict::Best | Verdict::Good), "{first:?}");
    // The answer does not wipe away what it says about the move before. But it does
    // not say what to play next.
    ui.get_by_label_contains("Played g4 ");
    ui.get_by_label_contains("Best move ");
    assert!(ui.query_by_label("Waiting for White's move").is_some());
    screenshot(&mut ui, "review-while-playing");
}

#[test]
fn a_loaded_game_is_reviewed_from_beginning_to_end() {
    let mut ui = launch_with(Settings { review: true, auto_analysis: false, ..modest() });
    // Black gives a piece away with the sixth move, and White does not notice.
    let pgn = "1. e4 e5 2. Nf3 Nc6 3. Bc4 Nf6 4. d3 Bc5 5. O-O d6 6. h3 Nxe4 7. a3 *";
    ui.event(Event::Paste(pgn.into()));
    ui.run_steps(3);
    wait(&mut ui, "everything is judged", |app| {
        app.review().judgements.len() == 13 && app.review().waiting == 0
    });
    let verdicts = verdicts(&ui);
    let bad = |v: &Option<Verdict>| {
        matches!(v, Some(Verdict::Inaccuracy | Verdict::Mistake | Verdict::Blunder))
    };
    assert!(bad(&verdicts[11]) && bad(&verdicts[12]), "{verdicts:?}");
    assert!(!verdicts[..8].iter().any(bad), "{verdicts:?}");
    assert!(ui.state().review().line.iter().all(|(_, chances)| chances.is_some()));
    screenshot(&mut ui, "review-loaded");
    // At the beginning there is no move to talk about.
    press(&mut ui, "First position");
    ui.get_by_label("Go through the moves to see how good they were");
    press(&mut ui, "Reset");
    ui.get_by_label("Judges every move as soon as it is played");
}

#[test]
fn the_review_never_mixes_up_two_games() {
    let mut ui = launch();
    press(&mut ui, "Game review");
    // The same number of moves, but none of them fits the other game.
    let games = ["1. a4 h5 2. a5 *", "1. e4 e5 2. Nf3 *"];
    for game in games {
        ui.event(Event::Paste(game.into()));
        ui.run_steps(2);
        wait(&mut ui, "everything is judged", |app| app.review().waiting == 0);
    }
    // In every single frame, what is said has to be about the game on the board.
    for button in ["Undo", "Redo", "Undo", "Redo", "Reset", "Undo"] {
        ui.get_by_label(button).click();
        for _ in 0..3 {
            ui.step();
            let app = ui.state();
            assert!(app.report().is_none_or(|r| r.pos == app.session.position().unwrap()));
            let game = app.session.game();
            for (id, judgement) in &app.review().judgements {
                assert!(game.reachable().contains(id), "{button}: {id:?} is of another game");
                let before = game.position(game.parent(*id).unwrap()).unwrap();
                assert!(judgement.better.is_none_or(|mv| before.is_legal(mv)), "{button}");
            }
        }
    }
}

#[test]
fn everything_is_visible_in_windows_of_any_size() {
    let sizes = [(860.0, 600.0), (960.0, 600.0), (1240.0, 860.0), (1536.0, 800.0)];
    let cases = [(false, true, true), (true, false, true), (true, true, false)];
    for (auto_respond, shown, review) in cases {
        let sides = if shown { Sides::BOTH } else { Sides::NONE };
        let settings = Settings {
            auto_respond,
            shown: sides,
            shown_in_play: sides,
            review,
            auto_analysis: false,
            ..modest()
        };
        let mut ui = launch_with(settings);
        for from_to in [("e2", "e4"), ("e7", "e5")] {
            drag(&mut ui, from_to.0, from_to.1);
        }
        for (width, height) in sizes {
            ui.set_size(vec2(width, height));
            ui.run_steps(5);
            let mut labels = vec![
                "Reset",
                "Undo",
                "Redo",
                "Copy FEN",
                "Copy PGN",
                "Paste",
                "Settings",
                "Flip board",
                "Edit board",
                "Auto respond",
                "Both",
                "Until sure",
                "Show best moves for",
                "Brilliant moves",
                "Previous move",
                "Game review",
                "e4",
                "e5",
            ];
            if review {
                labels.push("The course of the game");
            }
            labels.push(if shown { "Play Best Move" } else { "Waiting for White's move" });
            let mut rects: Vec<Rect> = labels.iter().map(|l| ui.get_by_label(l).rect()).collect();
            for side in ["White", "Black"] {
                labels.push(side);
                rects.push(ui.get_by_role_and_label(Role::CheckBox, side).rect());
            }
            let window = Rect::from_min_size(Pos2::ZERO, vec2(width, height));
            for (i, rect) in rects.iter().enumerate() {
                assert!(window.contains_rect(*rect), "{} at {width}: {rect:?}", labels[i]);
                let clash = rects[..i].iter().position(|r| r.intersects(rect.shrink(1.0)));
                assert_eq!(clash.map(|j| labels[j]), None, "{} at {width}", labels[i]);
            }
            let board = ui.state().board_rect().unwrap();
            let below = ui.get_by_label("Flip board").rect();
            assert!(below.top() > board.bottom() && below.right() <= board.right() + 1.0);
            assert!(board.width() > 0.44 * width.min(height * 1.4), "{board:?}");
            screenshot(&mut ui, &format!("size-{width}-{auto_respond}-{shown}-{review}"));
        }
    }
}

#[test]
fn a_game_against_the_engine() {
    let settings = Settings { auto_respond: true, move_seconds: 0.1, ..modest() };
    let mut ui = launch_with(settings);
    ui.run_steps(5);
    assert_eq!(ui.state().session.setup().turn, Color::White, "it is the user's turn");
    drag(&mut ui, "e2", "e4");
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);
    assert_eq!(ui.state().session.setup().fullmove_number, 2);

    // Taking back removes the engine's move together with one's own.
    ui.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    ui.run_steps(2);
    assert_eq!(ui.state().session.setup(), &Setup::standard());

    // Switched off, the engine leaves both sides to the user.
    ui.state_mut().settings.auto_respond = false;
    drag(&mut ui, "d2", "d4");
    wait_for_analysis(&mut ui);
    std::thread::sleep(Duration::from_millis(250));
    ui.run_steps(5);
    assert_eq!(ui.state().session.setup().turn, Color::Black);
    // And switched on again, it moves.
    ui.state_mut().settings.auto_respond = true;
    wait(&mut ui, "Black answers", |app| app.session.setup().turn == Color::White);

    // Looking at an old position does not make it play there.
    ui.key_press(Key::ArrowLeft);
    ui.run_steps(2);
    let looked_at = fen(&ui);
    std::thread::sleep(Duration::from_millis(250));
    ui.run_steps(5);
    assert_eq!(fen(&ui), looked_at);
}

#[test]
fn the_engine_can_play_both_sides_to_the_end() {
    let settings = Settings {
        auto_respond: true,
        engine_side: EngineSide::Both,
        move_seconds: 0.1,
        ..modest()
    };
    let mut ui = launch_with(settings);
    let start = Setup::from_fen("7k/8/8/8/8/8/R7/1R4K1 w - - 0 1").unwrap();
    ui.state_mut().session.load_setup(start);
    wait(&mut ui, "the game is over", |app| app.session.outcome().is_some());
    ui.run_steps(5);
    assert!(ui.query_by_label("Checkmate - White wins").is_some(), "the result is shown");
    assert_eq!(ui.state().engine_status(), Status::Idle);
    screenshot(&mut ui, "game-over");
}
