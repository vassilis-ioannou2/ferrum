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
- **FEN and PGN** by copy and paste
- **Sounds** for moves, captures, check and the end of the game, with a volume
  control

The [user guide](docs/GUIDE.md) explains the application.

## Install

You need a PC with a 64-bit Intel or AMD processor. The files are on the
[**Releases page**](../../releases). If there is nothing on it yet, go to
[Build it yourself](#build-it-yourself).

### Windows 10 and 11

1. Download the file that ends with **setup.exe** and open it.
2. If Windows shows a blue warning, click *More info* and then *Run anyway*. The
   warning appears because Ferrum has no paid signature.
3. Click through the installer. Ferrum is now in the start menu.

To use it without installing anything, download the **.zip** file instead, unpack it
and open `ferrum.exe`.

### Ubuntu, Linux Mint and Debian

1. Download the file that ends with **.deb**.
2. Open a terminal in the folder with the file and enter:

   ```
   sudo apt install ./ferrum_*.deb
   ```

3. Start *Ferrum* from the application menu.

### Other Linux systems

1. Download the file that ends with **.tar.gz**.
2. Open a terminal in the folder with the file and enter:

   ```
   tar -xf ferrum-*.tar.gz
   cd ferrum-*-x86_64
   ./install.sh
   ```

3. Start *Ferrum* from the application menu.

The system should be from 2022 or later, such as Ubuntu 22.04 or Debian 12.

### Update and remove

**Update:** delete the old download and install the new one in the same way. Your
settings and your last game are kept.

**Remove:**

- Windows: *Settings*, *Apps*, *Ferrum*, *Uninstall*
- Ubuntu, Linux Mint and Debian: `sudo apt remove ferrum`
- Other Linux systems: `./install.sh --uninstall` in the folder that you unpacked

If the window stays black or there is no sound, look
[here](docs/GUIDE.md#if-something-does-not-work).

## Build it yourself

This works on Windows and Linux. The first time it takes about ten minutes.

1. Install Rust from [rustup.rs](https://rustup.rs).
   - Windows: it offers to install the Visual Studio Build Tools as well. Accept that.
   - Ubuntu, Linux Mint and Debian: also run `sudo apt install build-essential`
   - Fedora: `sudo dnf install gcc`, Arch: `sudo pacman -S base-devel`
2. At the top of this page, click *Code* and *Download ZIP*. Unpack the file.
3. Open a terminal in the unpacked folder and enter:

   ```
   cargo run --release
   ```

Ferrum opens as soon as it is ready. The finished program is `target/release/ferrum`, on
Windows `ferrum.exe`: a single file that can be copied anywhere.

The engine alone, for other chess programs, is built with
`cargo build --release -p ferrum-engine`. The result is `target/release/ferrum-uci`.

### Packages

These commands make the files for the Releases page:

| Command | Result in `dist/` |
| --- | --- |
| `packaging/linux/package.sh` | `.tar.gz` and `.deb` |
| `powershell -ExecutionPolicy Bypass -File packaging\windows\package.ps1` | `.zip` and, if [NSIS](https://nsis.sourceforge.io) is installed, an installer |
| `packaging/windows/cross-package.sh` | the same for Windows, but made on Linux |

Linux packages that are made on Debian 13 need glibc 2.35 or newer. To support older
systems, make them there.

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
