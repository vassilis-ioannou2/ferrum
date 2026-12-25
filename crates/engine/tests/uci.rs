//! Talks to the UCI program the way other chess programs do.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

struct Program {
    child: Child,
    input: ChildStdin,
    output: Receiver<String>,
}

impl Program {
    fn start() -> Program {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ferrum-uci"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("the program starts");
        let input = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let (sender, output) = channel();
        std::thread::spawn(move || {
            lines.map_while(Result::ok).try_for_each(|line| sender.send(line))
        });
        let mut program = Program { child, input, output };
        program.say("setoption name Hash value 16");
        program
    }

    fn say(&mut self, command: &str) {
        writeln!(self.input, "{command}").expect("the program is still running");
    }

    /// Everything up to the line that starts like this.
    fn until(&self, start: &str) -> Vec<String> {
        let mut lines = Vec::new();
        while !lines.last().is_some_and(|line: &String| line.starts_with(start)) {
            let line = self.output.recv_timeout(Duration::from_secs(60));
            lines.push(line.unwrap_or_else(|_| panic!("no {start:?} after {lines:#?}")));
        }
        lines
    }

    fn quit(mut self) {
        self.say("quit");
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn the_usual_conversation() {
    let mut program = Program::start();
    program.say("uci");
    let greeting = program.until("uciok");
    for option in ["Hash", "Threads", "MultiPV", "Move Overhead", "Clear Hash", "Brilliant"] {
        let expected = format!("option name {option} type");
        assert!(greeting.iter().any(|line| line.starts_with(&expected)), "{option}");
    }
    program.say("isready");
    program.until("readyok");
    program.say("ucinewgame");
    program.say("position startpos moves e2e4 e7e5");
    program.say("go depth 6");
    let answer = program.until("bestmove").pop().unwrap();
    assert_eq!(answer.split_whitespace().count(), 4, "{answer}");
    program.quit();
}

#[test]
fn an_endless_search_answers_after_stop() {
    let mut program = Program::start();
    // The search comes to an end by itself here, as there is only one thing to find.
    program.say("position fen 7k/5K2/8/6Q1/8/8/8/8 w - - 0 1");
    program.say("go infinite");
    program.until("info depth 5 ");
    std::thread::sleep(Duration::from_millis(100));
    assert!(program.output.try_iter().all(|line| !line.starts_with("bestmove")));
    program.say("stop");
    program.until("bestmove");
    program.quit();
}

#[test]
fn a_search_for_mate_ends_when_there_is_one() {
    let mut program = Program::start();
    for (fen, moves) in [
        ("6k1/5ppp/8/8/8/8/8/R5K1 w - - 0 1", 1),
        ("r2r3k/6pp/7N/8/2Q5/8/6PP/6K1 w - - 0 1", 2),
        ("8/8/8/8/8/2k5/1r6/K7 b - - 0 1", 3),
    ] {
        program.say(&format!("position fen {fen}"));
        program.say(&format!("go mate {moves}"));
        let lines = program.until("bestmove");
        let mut mate = lines.iter().filter_map(|line| line.split("score mate ").nth(1));
        let last = mate.next_back().unwrap().split(' ').next().unwrap();
        assert!((1..=moves).contains(&last.parse().unwrap()), "{fen}: {last}");
    }
    // If there is none, it can still be stopped.
    program.say("position startpos");
    program.say("go mate 3");
    program.until("info depth 6 ");
    program.say("stop");
    program.until("bestmove");
    program.quit();
}

#[test]
fn nonsense_is_answered_politely() {
    let mut program = Program::start();
    for text in ["hello", "position", "position fen x", "position startpos moves e2e5"] {
        program.say(text);
        program.until("info string");
    }
    for text in ["setoption name Hash value many", "setoption name Style value wild"] {
        program.say(text);
        program.until("info string cannot set option");
    }
    // What was set up before is still there.
    program.say("d");
    assert!(program.until("key").iter().any(|line| line.contains("PPPPPPPP/RNBQKBNR w KQkq")));
    program.quit();
}
