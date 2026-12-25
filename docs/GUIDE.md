# Ferrum user guide

- [First steps](#first-steps)
- [The board](#the-board)
- [Best moves](#best-moves)
- [Play against the engine](#play-against-the-engine)
- [Game review](#game-review)
- [Brilliant moves](#brilliant-moves)
- [Set up a position](#set-up-a-position)
- [Copy and paste](#copy-and-paste)
- [Settings](#settings)
- [Keys](#keys)
- [If something does not work](#if-something-does-not-work)
- [Limits](#limits)
- [Where Ferrum keeps its files](#where-ferrum-keeps-its-files)
- [The engine in other chess programs](#the-engine-in-other-chess-programs)

## First steps

1. **Move a piece.** Click it and then its new square, or drag it.
2. **Look at the top right.** There you see who is better, and the best moves. The green
   arrow on the board shows the best one.
3. **Play one of them.** Click it in the list, or click *Play Best Move*.
4. **Take it back** with *Undo* at the top.

That is all you need to know. The rest of this page explains the features one by one.

## The board

| You want to | Do this |
| --- | --- |
| Move a piece | Click it and then its new square, or drag it |
| Put a piece back that you have picked up | Right-click, or press `Esc` |
| Go through the game | Turn the mouse wheel over the board, press `←` and `→`, or click a move in the list at the bottom right |
| Take a move back | *Undo* at the top. *Redo* brings it back |
| Start again | *Reset* at the top. *Undo* brings the old game back |
| Look from the other side | *Flip board* below the board |
| Delete the end of a game | Right-click a move in the list, then *Delete from here* |

- You can move White and Black whenever you like. If one side moves twice in a row, the list
  shows a pass (`--`) in between.
- A game is always one straight line. If you go back and play something else, the new move
  replaces what came after it.
- There is no need to save. Your game is back when you start Ferrum again.

## Best moves

- The **big number** says who is better, in pawns and always for White. `+0.50` means that
  White is half a pawn ahead, `−2.00` that Black is two pawns ahead. `M5` means that White
  mates in five moves, `−M5` that Black does.
- The **bar** next to the board shows the same: the more white, the better for White.
- The **list** has the best moves and how the game could go on. Click a move to play it. Point
  at it to see it on the board.
- **Show best moves for** has a box for *White* and one for *Black*. Tick those you want to
  see.
- **Play Best Move** plays the best move for the side whose turn it is.
- **Stop** ends the analysis, **Continue** goes on with it.

Ferrum never moves by itself, unless you turn on *Auto respond*.

## Play against the engine

1. At **It plays**, choose the side of the engine. With *Both*, it plays against itself.
2. At **It thinks**, choose how long. *Until sure* takes a minute at most.
3. Turn on **Auto respond**.
4. Make your move. The engine answers.

Good to know:

- The best moves for your side are hidden while you play. If you want help, tick your side at
  *Show best moves for*. Ferrum remembers this choice separately from the one for analysing.
- *Undo* takes back the engine's move together with yours.
- If you go back to an earlier position, the engine waits. Click *Play Best Move* to go on from
  there.
- *Auto respond* is always off when Ferrum starts.
- Chess websites and tournaments forbid help from an engine in games against other people.

## Game review

1. Play a game, or copy one from a website and click *Paste*.
2. Tick **Game review**.

Every move is judged, and from then on each new one as soon as it is played. A long game takes
a minute or two. After that, Ferrum looks at the mistakes a second time and more closely, so a
mark can still change.

| Mark | Meaning |
| --- | --- |
| `!!` | Brilliant, see [below](#brilliant-moves) |
| Star | The best move |
| Check mark | Good, hardly worse than the best move |
| `?!` | Inaccuracy, costs 5 to 10 % of the chances to win |
| `?` | Mistake, costs 10 to 20 % |
| `??` | Blunder, costs more than 20 % |

- **Played** is the last move. **Best move** is what would have been better. Point at it to see
  it on the board.
- The **graph** shows the whole game: the more white, the better for White. Click it to go
  there.
- The **percentages** next to it say how close each side came to the best moves.

They are calculated as on Lichess, and the marks have the limits of Chess.com. The numbers are
not exactly the same as there, because a different engine is at work.

## Brilliant moves

Tick **Brilliant moves**, and the engine goes for sacrifices: in the list of best moves, with
*Play Best Move* and with *Auto respond*.

A brilliant move really gives something away. The opponent takes a piece, or a rook for a
smaller piece, and it does not come back with the next moves, perhaps never. What it was good for
shows later: a checkmate, a fork, or something better that is won.

- In the list, a sacrifice is teal, has the mark `!!` and comes first.
- When it has been played, it gets its `!!` as soon as it is clear that something is really
  lost, often only when the opponent takes.
- The engine still plays to win. It only gives something away if that is as good as its best
  move, or nearly.

Do not expect one in every game. The position has to allow it, and often it takes a mistake by
the opponent.

## Set up a position

1. Click **Edit board** below the board. All rules are off now.
2. Drag pieces from the right onto the board. Or select one and click the squares.
3. Move pieces to any square. Drag them off the board or right-click them to remove them.
4. Choose the **side to move**. Castling and en passant are there as well, if you need them.
5. Click **Done**.

*Clear board* and *Starting position* save time. *Undo* takes back the last step, *Discard
changes* all of them. You can also type or paste a FEN.

Every position is allowed, however strange. If the engine cannot analyse it, for example because
a king is missing, Ferrum says why.

## Copy and paste

Chess programs and websites exchange positions as a line of text called **FEN**, and whole games
as a text called **PGN**.

- **Copy FEN** copies the position on the board.
- **Copy PGN** copies the game. Paste it into a text file to keep it for good.
- **Paste** loads either of them. If there are several games in the text, you choose one.

Copy the text itself, not the link to a page. Of a game with side lines, only the main line is
loaded.

On Windows and Linux, you can also open a PGN file with Ferrum from the file manager. On Windows,
on a Mac, and on Linux with X11, you can drop it onto the window.

## Settings

The button is at the top right. The most important ones:

- **Board colours** and **Pieces**: what the board looks like.
- **Sound**: on or off, and how loud.
- **Power**: how much of the computer the engine may use. *Medium* is strong and leaves the computer
  pleasant to use. *High* is the strongest, but makes it warm. *Low* is quiet and saves the battery.
  With *Custom* you choose yourself. No setting takes so much that other programs stop working.
- **Analyse for**: how long the engine thinks about each position.
- **Show**: how many best moves are in the list. The fewer, the stronger the engine is.

## Keys

On a Mac, press `⌘` instead of `Ctrl`.

| Key | Action |
| --- | --- |
| `←` `→` | Previous, next move |
| `↑` `↓` or `Home` `End` | First, last position |
| `Space` | Play the best move |
| `A` | Start or stop the analysis |
| `E` | Edit the board, and again when done |
| `F` | Flip the board |
| `Esc` | Put a piece back, close the settings |
| `Ctrl+Z` `Ctrl+Y` | Undo, redo |
| `Ctrl+C` | Copy the position as FEN |
| `Ctrl+V` | Paste a FEN or PGN |
| `Ctrl+N` | Reset |

## If something does not work

- **The window stays black or does not open.** Update the graphics driver. If that does not help,
  start Ferrum with the environment variable `FERRUM_RENDERER` set to `opengl` or `gpu`. These are
  two different ways to draw the window.
- **There is no sound on Linux.** Install the package `libasound2t64`, on older systems
  `libasound2`. With PipeWire, `pipewire-alsa` is needed too.
- **Windows warns about Ferrum.** It does that for every program without a paid signature. Click
  *More info* and then *Run anyway*.
- **macOS does not open Ferrum.** The reason is the same. Click *Done*, not *Move to Trash*. Then
  open *System Settings* → *Privacy & Security*, scroll down and click *Open Anyway*.

## Limits

- **Where it was tested**: on Debian 13, on macOS 15 and 26, and on Windows Server 2022 and 2025,
  which are close relatives of Windows 10 and 11. Others should work as well.
- **ARM processors** are only supported in Macs.
- **Chess960** and other variants are not supported.
- **Side lines** of a game are not kept. **Comments** are shown, but cannot be changed.
- **Dropping a file** onto the window does not work on Linux with Wayland, which most systems use
  today.
- **Language**: English only.

## Where Ferrum keeps its files

| | Settings | Last game |
| --- | --- | --- |
| Windows | `%APPDATA%\Ferrum\config` | `%APPDATA%\Ferrum\data` |
| Mac | `~/Library/Application Support/Ferrum` | the same folder |
| Linux | `~/.config/ferrum` | `~/.local/share/ferrum` |

Delete these folders to get rid of them.

## The engine in other chess programs

`ferrum-uci` is the engine alone. It comes with every download. Chess programs such as Cute
Chess, Arena or Banksia can use it: add it there as a UCI engine. On a Mac, it is inside Ferrum:
`/Applications/Ferrum.app/Contents/MacOS/ferrum-uci`. If you build Ferrum yourself,
`cargo build --release -p ferrum-engine` makes it.
