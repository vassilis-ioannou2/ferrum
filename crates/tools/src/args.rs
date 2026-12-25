//! Minimal command line parsing: `--name value` pairs and flags.

use std::fmt::Display;
use std::str::FromStr;

pub struct Args(Vec<String>);

impl Args {
    pub fn new(args: impl Iterator<Item = String>) -> Args {
        Args(args.collect())
    }

    /// Removes `--name value` and returns the value.
    pub fn text(&mut self, name: &str) -> Option<String> {
        let at = self.0.iter().position(|a| a == name)?;
        self.0.remove(at);
        if at >= self.0.len() {
            fail(format!("{name} needs a value"));
        }
        Some(self.0.remove(at))
    }

    pub fn get<T: FromStr>(&mut self, name: &str, default: T) -> T {
        self.optional(name).unwrap_or(default)
    }

    pub fn optional<T: FromStr>(&mut self, name: &str) -> Option<T> {
        let text = self.text(name)?;
        match text.parse() {
            Ok(value) => Some(value),
            Err(_) => fail(format!("{name}: cannot understand {text:?}")),
        }
    }

    pub fn flag(&mut self, name: &str) -> bool {
        let at = self.0.iter().position(|a| a == name);
        at.map(|at| self.0.remove(at)).is_some()
    }

    /// The next argument that does not belong to an option.
    pub fn positional(&mut self) -> Option<String> {
        (!self.0.is_empty()).then(|| self.0.remove(0))
    }

    /// Complains about anything that was not understood.
    pub fn done(self) {
        if !self.0.is_empty() {
            fail(format!("unexpected arguments: {}", self.0.join(" ")));
        }
    }
}

pub fn fail(message: impl Display) -> ! {
    eprintln!("error: {message}");
    std::process::exit(2);
}
