# Ferrum

A chess board with a strong engine inside, for Windows and Linux. Put any position on it
or play through a game, and Ferrum shows you the best moves while you move the pieces.

![Ferrum analysing a position](docs/images/analysis.png)

**[Install](#install)** · **[Build it yourself](#build-it-yourself)** · **[Update](#update)** ·
**[Uninstall](#uninstall)** · **[User guide](docs/GUIDE.md)**

## What it can do

- **Best moves**: for whatever is on the board, with an evaluation and an arrow. You decide
  whether you see them for White, for Black or for both.
- **Auto respond**: the engine answers by itself. Play against it, or let it play both sides.
- **Game review**: every move is judged as soon as it is played, next to the move that would
  have been best.
- **Brilliant moves**: tick a box, and the engine goes for sound sacrifices.
- **Board editor**: any pieces on any squares, as many as you like.
- **Undo and redo** for everything. Your last game is back when you start Ferrum again.
- **Copy and paste** positions (FEN) and whole games (PGN).

The engine was written from scratch for this program. It learned chess only from games
against itself, and there is no other engine inside. Ferrum works without the internet.

## Install

You need a PC with a 64-bit Intel or AMD processor and Windows 10, Windows 11 or a Linux
system from 2022 or later. There are two ways:

| | |
| --- | --- |
| **Download it** (easy) | The finished program, nothing to compile. Follow the steps below. |
| **Build it yourself** | Make the program from the source code. Go to [Build it yourself](#build-it-yourself). |

All downloads are on the [**Releases page**](../../releases/latest), under *Assets*.

### Windows

1. Download the file that ends with **setup.exe** and open it.
2. If a blue window appears, click *More info* and then *Run anyway*. Windows shows it for
   every program without a paid signature.
3. Click through the installer. Ferrum is now in the start menu.

You do not want to install anything? Download the file that ends with **windows-x86_64.zip**,
unpack it and open `ferrum.exe`.

### Ubuntu, Linux Mint and Debian

1. Download the file that ends with **.deb**.
2. Open a terminal in the folder with the file and enter:

   ```
   sudo apt install ./ferrum_*.deb
   ```

3. Ferrum is now in the application menu.

### Other Linux systems

1. Download the file that ends with **.tar.gz**.
2. Open a terminal in the folder with the file and enter:

   ```
   tar -xf ferrum-*.tar.gz
   cd ferrum-*-x86_64
   ./install.sh
   ```

3. Ferrum is now in the application menu.

## Build it yourself

The first time, this takes about ten minutes.

1. Install Rust from [rustup.rs](https://rustup.rs). You also need a C compiler:

   - Windows: the Rust installer offers the *Visual Studio Build Tools*. Accept that.
   - Ubuntu, Linux Mint, Debian: `sudo apt install build-essential`
   - Fedora: `sudo dnf install gcc`
   - Arch: `sudo pacman -S base-devel`

2. At the top of this page, click *Code* and then *Download ZIP*. Unpack the file.
3. Open a terminal in the unpacked folder and enter:

   ```
   cargo run --release
   ```

Ferrum opens when it is ready. The finished program is `target/release/ferrum`, on Windows
`ferrum.exe`. It is a single file that you can copy anywhere.

## Update

Delete the old download and install the new one in the same way. Your settings and your last
game stay.

## Uninstall

- **Windows**: *Settings* → *Apps* → *Ferrum* → *Uninstall*
- **Ubuntu, Linux Mint, Debian**: `sudo apt remove ferrum`
- **Other Linux systems**: `./install.sh --uninstall` in the folder that you unpacked
- **Without installation, or built yourself**: delete the folder

Your settings and your last game stay on the computer. The guide says
[where they are](docs/GUIDE.md#where-ferrum-keeps-its-files), if you want to delete them too.

## More

- [User guide](docs/GUIDE.md): everything the program can do, step by step
- [The engine](docs/ENGINE.md): how it works and how strong it is
- [Artwork](crates/app/assets/NOTICE.txt): who made the pieces and fonts, and their licences
