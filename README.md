# Ferrum

A desktop chess board with its own engine for Windows and Linux. Put any
position on the board or play through a game, and Ferrum shows what it thinks
of it while you move: the best move, alternatives and an evaluation.

![Ferrum analysing a position](docs/images/analysis.png)

The engine was written from scratch for this application, in Rust like
everything else. Its evaluation is a neural network that learned chess only
from games the engine played against itself. Ferrum contains no other engine and
does not need one.

- **Analysis in the background** of whatever is on the board, with candidate
  moves, expected continuations, an arrow for the best move and an evaluation bar
- **A board editor without rules**: any number of any pieces on any squares
- **Auto respond**: the engine plays White, Black or both by itself, for a game
  against it or to answer somebody else's moves
- **Game review**: every move is judged as soon as it is played, next to the one that
  would have been best
- **Brilliant moves**: if you like, the engine goes for sound sacrifices without
  risking the game for them
- **Complete game history** with undo and redo
- **FEN and PGN** by copy and paste or drag and drop
- **Sounds** for moves, captures, check and the end of the game, with a volume
  control

The [user guide](docs/GUIDE.md) explains the application.

## Installing

The packages in `dist/` are made by the scripts [described below](#packages).

**Windows 10 and 11:** run `ferrum-1.0.0-windows-x86_64-setup.exe`, or unpack the
ZIP file anywhere and start `ferrum.exe`. The program is not signed, so Windows
may show a warning the first time.

**Debian, Ubuntu and relatives:** `sudo apt install ./ferrum_1.0.0_amd64.deb`

**Other Linux distributions:** unpack `ferrum-1.0.0-linux-x86_64.tar.gz` and start
`bin/ferrum`, or run `./install.sh` to add it to the application menu.

A 64-bit x86 processor is needed. A package made on Debian 13 runs on Linux systems
with glibc 2.35 or newer; that includes Debian 12 and Ubuntu 22.04. To support older
ones, build it there.

## Building from source

Install Rust 1.95 or newer from [rustup.rs](https://rustup.rs) and a linker:

- **Windows:** the installer of rustup offers to install the Visual Studio Build
  Tools with the C++ workload. Accept that.
- **Debian, Ubuntu:** `sudo apt install build-essential`
- **Fedora:** `sudo dnf install gcc`
- **Arch:** `sudo pacman -S base-devel`

Then, in the project folder on either system:

```
cargo run --release
```

The finished program is `target/release/ferrum` (`ferrum.exe` on Windows). It is a
single file that contains everything it needs. For the engine as a separate
UCI program, use `cargo build --release -p ferrum-engine`; the result is
`target/release/ferrum-uci`.

### Packages

| Command | Result in `dist/` |
| --- | --- |
| `packaging/linux/package.sh` | `.tar.gz` and `.deb` |
| `powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1` | `.zip` and, if [NSIS](https://nsis.sourceforge.io) is installed, an installer |
| `packaging/windows/cross-package.sh` | the same for Windows, but made on Linux |

## Development

| Folder | Content |
| --- | --- |
| `crates/core` | Chess rules, positions, FEN, SAN, PGN and the game tree |
| `crates/engine` | The engine: search, neural network, UCI program |
| `crates/app` | The desktop application, made with [egui](https://github.com/emilk/egui) |
| `crates/tools` | Benchmarks, engine matches, training and tuning |

```
cargo test --workspace              # all tests, a few minutes the first time
cargo run --release -p ferrum-tools -- bench    # speed, depth and memory
cargo run --release -p ferrum-tools -- perft 6  # count and time the move generator
```

- [docs/ENGINE.md](docs/ENGINE.md) explains how the engine works, how strong it is
  and how it was measured, trained and tuned.
- [docs/STATUS.md](docs/STATUS.md) lists what is finished, tested and missing.

## Artwork and libraries

The piece drawings and fonts come from other authors, who allow their use; see
[NOTICE.txt](crates/app/assets/NOTICE.txt). Every package contains the licences of
all artwork and libraries in it.
