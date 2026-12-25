//! User preferences and where they are stored.

use ferrum_core::Color;
use ferrum_engine::system;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::{fs, io};

/// Files the application keeps for itself.
#[derive(Clone, Debug, Default)]
pub struct Storage {
    pub settings: Option<PathBuf>,
    /// The game that was last worked on.
    pub autosave: Option<PathBuf>,
}

impl Storage {
    /// The usual places for the current user: `~/.config/ferrum` and
    /// `~/.local/share/ferrum` on Linux, `%APPDATA%\Ferrum` on Windows and
    /// `~/Library/Application Support/Ferrum` on a Mac.
    pub fn standard() -> Storage {
        match directories::ProjectDirs::from("", "", "Ferrum") {
            Some(dirs) => Storage {
                settings: Some(dirs.config_dir().join("settings.json")),
                autosave: Some(dirs.data_dir().join("autosave.json")),
            },
            None => Storage::default(),
        }
    }
}

/// Which side the engine plays by itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum EngineSide {
    White,
    #[default]
    Black,
    Both,
}

impl EngineSide {
    pub const ALL: [(EngineSide, &str); 3] =
        [(EngineSide::White, "White"), (EngineSide::Black, "Black"), (EngineSide::Both, "Both")];

    pub fn plays(self, color: Color) -> bool {
        match self {
            EngineSide::White => color == Color::White,
            EngineSide::Black => color == Color::Black,
            EngineSide::Both => true,
        }
    }
}

/// One of the two sides, both or none.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Sides {
    pub white: bool,
    pub black: bool,
}

impl Sides {
    pub const NONE: Sides = Sides { white: false, black: false };
    pub const BOTH: Sides = Sides { white: true, black: true };

    pub fn has(self, color: Color) -> bool {
        match color {
            Color::White => self.white,
            Color::Black => self.black,
        }
    }
}

/// How long the engine thinks before it plays a move.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Thinking {
    /// Always the same time.
    #[default]
    Fixed,
    /// Until it is sure which move is best.
    UntilSure,
}

/// How much of the computer the engine may use.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Power {
    Low,
    #[default]
    Medium,
    High,
    /// What the user has set, within reason.
    Custom,
}

impl Power {
    pub const ALL: [(Power, &str); 4] = [
        (Power::Low, "Low"),
        (Power::Medium, "Medium"),
        (Power::High, "High"),
        (Power::Custom, "Custom"),
    ];
}

/// What the engine gets to work with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Resources {
    pub threads: usize,
    pub hash_mb: usize,
}

/// What a computer has to offer. No setting asks for more than it can give
/// without becoming slow for everything else.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Computer {
    pub threads: usize,
    pub memory_mb: usize,
}

/// Less than this makes no sense, and more helps only in very long analyses.
pub const HASH_RANGE_MB: (usize, usize) = (16, 4096);

/// The largest power of two that is not greater than `n`, within the range that
/// is useful for the hash table.
fn hash_size(n: usize) -> usize {
    let (least, most) = HASH_RANGE_MB;
    1 << n.clamp(least, most).ilog2()
}

impl Computer {
    /// The one this is running on.
    pub fn this() -> Computer {
        static THIS: OnceLock<Computer> = OnceLock::new();
        *THIS.get_or_init(|| Computer {
            threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
            // Whoever does not tell probably has not much.
            memory_mb: system::memory().map_or(2048, |m| m.total),
        })
    }

    /// Leaves something for the window and for other programs.
    pub fn most_threads(self) -> usize {
        match self.threads {
            0..=1 => 1,
            n @ 2..=5 => n - 1,
            n => n - 2,
        }
    }

    pub fn most_hash_mb(self) -> usize {
        hash_size(self.memory_mb / 4)
    }

    /// What the levels mean here. `Custom` starts out as `Medium`.
    pub fn resources(self, power: Power) -> Resources {
        let most = self.most_threads();
        match power {
            Power::Low => Resources {
                threads: (self.threads / 4).clamp(1, most),
                hash_mb: hash_size((self.memory_mb / 32).min(64)),
            },
            Power::Medium | Power::Custom => Resources {
                threads: (self.threads / 2).clamp(1, most),
                hash_mb: hash_size((self.memory_mb / 16).min(256)),
            },
            Power::High => {
                Resources { threads: most, hash_mb: hash_size((self.memory_mb / 8).min(1024)) }
            }
        }
    }
}

/// Colour scheme of the squares.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum BoardStyle {
    #[default]
    Slate,
    Walnut,
    Forest,
    Ocean,
    Rose,
    Steel,
}

impl BoardStyle {
    pub const ALL: [BoardStyle; 6] = [
        BoardStyle::Slate,
        BoardStyle::Walnut,
        BoardStyle::Forest,
        BoardStyle::Ocean,
        BoardStyle::Rose,
        BoardStyle::Steel,
    ];

    pub fn name(self) -> &'static str {
        match self {
            BoardStyle::Slate => "Slate",
            BoardStyle::Walnut => "Walnut",
            BoardStyle::Forest => "Forest",
            BoardStyle::Ocean => "Ocean",
            BoardStyle::Rose => "Rose",
            BoardStyle::Steel => "Steel",
        }
    }
}

/// Artwork of the pieces.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum PieceSet {
    #[default]
    Classic,
    Chessnut,
    Modern,
    Celtic,
    Fantasy,
    Spatial,
}

impl PieceSet {
    pub const ALL: [PieceSet; 6] = [
        PieceSet::Classic,
        PieceSet::Chessnut,
        PieceSet::Modern,
        PieceSet::Celtic,
        PieceSet::Fantasy,
        PieceSet::Spatial,
    ];

    pub fn name(self) -> &'static str {
        match self {
            PieceSet::Classic => "Classic",
            PieceSet::Chessnut => "Chessnut",
            PieceSet::Modern => "Modern",
            PieceSet::Celtic => "Celtic",
            PieceSet::Fantasy => "Fantasy",
            PieceSet::Spatial => "Spatial",
        }
    }
}

/// Everything the user can choose.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub power: Power,
    /// These three only matter with [`Power::Custom`]. A depth of 0 means that
    /// there is no limit.
    pub threads: usize,
    pub hash_mb: usize,
    pub max_depth: u32,
    /// Seconds to analyse a position; 0 means until stopped.
    pub analysis_seconds: f32,
    /// Number of candidate moves to show.
    pub lines: usize,
    pub auto_analysis: bool,
    /// The sides whose best moves are shown. Whoever plays against the engine wants
    /// something else than whoever analyses a game, so there are two of these.
    pub shown: Sides,
    pub shown_in_play: Sides,

    /// The engine plays one side, or both, by itself.
    pub auto_respond: bool,
    pub engine_side: EngineSide,
    /// The engine prefers brilliant moves, as long as they are good enough.
    pub brilliant: bool,
    pub thinking: Thinking,
    /// Seconds the engine takes for its own moves if that is a fixed time.
    pub move_seconds: f32,
    /// Seconds after which it plays even if it is not sure. There is no control for
    /// this one.
    pub longest_seconds: f32,

    /// Judge every move as soon as it is played.
    pub review: bool,

    pub board_style: BoardStyle,
    pub piece_set: PieceSet,
    /// Black at the bottom.
    pub flipped: bool,
    pub animations: bool,
    pub coordinates: bool,
    /// Dots on the squares a piece can go to.
    pub show_targets: bool,
    /// An arrow for the best move.
    pub show_arrows: bool,
    pub sound: bool,
    /// From 0 to 1.
    pub volume: f32,

    /// Size of the window while it is not maximised.
    pub window: [f32; 2],
    pub maximized: bool,
}

pub const MAX_LINES: usize = 5;
pub const MAX_DEPTH: u32 = 60;
/// How long a position can be analysed. The last one is without a limit.
pub const ANALYSIS_TIMES: [(f32, &str); 4] =
    [(10.0, "10 s"), (60.0, "1 min"), (300.0, "5 min"), (0.0, "No limit")];
/// How long the engine can think about each of its own moves.
pub const MOVE_TIMES: [(f32, &str); 4] =
    [(1.0, "1 s"), (3.0, "3 s"), (10.0, "10 s"), (30.0, "30 s")];
/// Everything still fits into a window of this size.
pub const MIN_WINDOW: [f32; 2] = [860.0, 600.0];

impl Default for Settings {
    fn default() -> Self {
        let Resources { threads, hash_mb } = Computer::this().resources(Power::Custom);
        Settings {
            power: Power::default(),
            threads,
            hash_mb,
            max_depth: 0,
            // Long enough for a solid answer without draining a battery.
            analysis_seconds: 60.0,
            lines: 3,
            auto_analysis: true,
            shown: Sides::BOTH,
            shown_in_play: Sides::NONE,
            auto_respond: false,
            engine_side: EngineSide::default(),
            brilliant: false,
            thinking: Thinking::default(),
            move_seconds: 3.0,
            longest_seconds: 60.0,
            review: false,
            board_style: BoardStyle::default(),
            piece_set: PieceSet::default(),
            flipped: false,
            animations: true,
            coordinates: true,
            show_targets: true,
            show_arrows: true,
            sound: true,
            volume: 0.7,
            window: [1240.0, 860.0],
            maximized: false,
        }
    }
}

impl Settings {
    /// The sides whose best moves are shown at the moment.
    pub fn shown_now(&self) -> Sides {
        if self.auto_respond { self.shown_in_play } else { self.shown }
    }

    pub fn shown_now_mut(&mut self) -> &mut Sides {
        if self.auto_respond { &mut self.shown_in_play } else { &mut self.shown }
    }

    /// What the engine gets to work with.
    pub fn resources(&self) -> Resources {
        match self.power {
            Power::Custom => Resources { threads: self.threads, hash_mb: self.hash_mb },
            level => Computer::this().resources(level),
        }
    }

    /// The deepest iteration to search, if there is a limit.
    pub fn depth_limit(&self) -> Option<u32> {
        (self.power == Power::Custom && self.max_depth > 0).then_some(self.max_depth)
    }

    /// Forces every value into its supported range.
    pub fn sanitize(&mut self) {
        /// The nearest of the times on offer.
        fn nearest(times: &[(f32, &str)], wanted: f32) -> f32 {
            let distance = |t: f32| (t.ln() - wanted.ln()).abs();
            let limited = times.iter().map(|(t, _)| *t).filter(|t| *t > 0.0);
            limited.min_by(|a, b| distance(*a).total_cmp(&distance(*b))).unwrap_or(wanted)
        }
        let within =
            |v: f32, min: f32, max: f32| if v.is_finite() { v.clamp(min, max) } else { min };
        let computer = Computer::this();
        self.threads = self.threads.clamp(1, computer.most_threads());
        self.hash_mb = hash_size(self.hash_mb.min(computer.most_hash_mb()));
        self.max_depth = self.max_depth.min(MAX_DEPTH);
        // Who never wanted a limit does not get one.
        self.analysis_seconds = match within(self.analysis_seconds, 0.0, 3600.0) {
            wanted if wanted > 0.0 => nearest(&ANALYSIS_TIMES, wanted),
            _ => 0.0,
        };
        self.move_seconds = nearest(&MOVE_TIMES, within(self.move_seconds, 0.1, 3600.0));
        self.longest_seconds = within(self.longest_seconds, 1.0, 3600.0);
        self.lines = self.lines.clamp(1, MAX_LINES);
        self.volume = within(self.volume, 0.0, 1.0);
        for (side, min) in self.window.iter_mut().zip(MIN_WINDOW) {
            *side = within(*side, min, 16_384.0);
        }
    }

    /// Reads settings. Whatever is missing or cannot be understood keeps its
    /// default, so the file survives updates in both directions.
    pub fn load(path: &Path) -> Settings {
        let text = fs::read_to_string(path).unwrap_or_default();
        let stored: serde_json::Map<String, Value> =
            serde_json::from_str(&text).unwrap_or_default();
        let mut settings = Settings::default();
        for (name, value) in stored {
            // One by one, so that a single bad value does not spoil the others.
            let changed = serde_json::to_value(&settings).and_then(|mut all| {
                all[name] = value;
                serde_json::from_value(all)
            });
            settings = changed.unwrap_or(settings);
        }
        settings.sanitize();
        settings
    }

    /// Writes via a temporary file so that a crash cannot truncate the old one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let temporary = path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_string_pretty(self)?)?;
        fs::rename(&temporary, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir()
            .join(format!("ferrum-test-{}-{name}", std::process::id()))
            .join("s.json")
    }

    #[test]
    fn survive_a_restart() {
        let path = temp_file("roundtrip");
        let settings = Settings {
            lines: 5,
            flipped: true,
            piece_set: PieceSet::Modern,
            auto_respond: true,
            engine_side: EngineSide::White,
            move_seconds: 10.0,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        settings.save(&path).unwrap();
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn damaged_files_fall_back_to_defaults() {
        let path = temp_file("damaged");
        assert_eq!(Settings::load(&path), Settings::default());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        // Unknown fields are ignored, missing ones defaulted, wild ones tamed.
        fs::write(
            &path,
            r#"{"lines": 99, "threads": 0, "hash_mb": 0, "window": [9, 1e9], "new": 1}"#,
        )
        .unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded.window, [860.0, 16_384.0]);
        assert_eq!((loaded.lines, loaded.threads, loaded.hash_mb), (MAX_LINES, 1, 16));
        assert!(loaded.auto_analysis);
        // A value from another version concerns nothing but itself.
        fs::write(&path, r#"{"lines": 2, "piece_set": "Marble", "threads": "x", "flipped": true}"#)
            .unwrap();
        let expected = Settings { lines: 2, flipped: true, ..Settings::default() };
        assert_eq!(Settings::load(&path), expected);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn no_setting_overwhelms_the_computer() {
        let levels = [Power::Low, Power::Medium, Power::High];
        for threads in [1, 2, 4, 6, 8, 12, 16, 64, 256] {
            for memory_mb in [512, 2048, 4000, 7278, 16_000, 64_000] {
                let computer = Computer { threads, memory_mb };
                let all = levels.map(|level| computer.resources(level));
                for (r, level) in all.iter().zip(levels) {
                    let what = format!("{level:?} with {threads} threads and {memory_mb} MB");
                    assert!(r.threads >= 1 && r.threads <= computer.most_threads(), "{what}");
                    assert!(threads < 2 || r.threads < threads, "{what}: {r:?}");
                    assert!(r.hash_mb <= computer.most_hash_mb(), "{what}: {r:?}");
                    assert!(r.hash_mb <= memory_mb / 4, "{what}: {r:?}");
                }
                assert!(all.is_sorted_by_key(|r| (r.threads, r.hash_mb)), "{all:?}");
            }
        }
        // The one on which everything at maximum almost led to a standstill.
        let laptop = Computer { threads: 12, memory_mb: 7278 };
        let resources = |threads, hash_mb| Resources { threads, hash_mb };
        assert_eq!(laptop.resources(Power::Low), resources(3, 64));
        assert_eq!(laptop.resources(Power::Medium), resources(6, 256));
        assert_eq!(laptop.resources(Power::High), resources(10, 512));
        assert_eq!((laptop.most_threads(), laptop.most_hash_mb()), (10, 1024));

        let greedy =
            Settings { power: Power::Custom, threads: 999, hash_mb: 65_536, ..Settings::default() };
        let mut tamed = greedy;
        tamed.sanitize();
        let computer = Computer::this();
        assert_eq!(tamed.resources(), resources(computer.most_threads(), computer.most_hash_mb()));
    }

    #[test]
    fn own_values_count_only_with_the_custom_level() {
        let own = Settings { threads: 1, hash_mb: 16, max_depth: 9, ..Settings::default() };
        assert_eq!(own.resources(), Computer::this().resources(Power::Medium));
        assert_eq!(own.depth_limit(), None);
        let own = Settings { power: Power::Custom, ..own };
        assert_eq!(own.resources(), Resources { threads: 1, hash_mb: 16 });
        assert_eq!(own.depth_limit(), Some(9));
    }

    #[test]
    fn times_from_older_versions_become_the_nearest_on_offer() {
        for (before, after) in [(0.0, 0.0), (1.0, 10.0), (45.0, 60.0), (60.0, 60.0), (600.0, 300.0)]
        {
            let mut settings = Settings { analysis_seconds: before, ..Settings::default() };
            settings.sanitize();
            assert_eq!(settings.analysis_seconds, after, "{before}");
        }
        for (before, after) in [(0.1, 1.0), (3.0, 3.0), (7.5, 10.0), (60.0, 30.0)] {
            let mut settings = Settings { move_seconds: before, ..Settings::default() };
            settings.sanitize();
            assert_eq!(settings.move_seconds, after, "{before}");
        }
    }
}
