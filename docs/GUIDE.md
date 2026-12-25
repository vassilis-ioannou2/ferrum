# Using Ferrum

Ferrum is a chess board that thinks along. Whatever stands on it, the engine
analyses it at once and shows the best move, alternatives and an evaluation.

## The window

- **The line at the top** has the buttons *Reset* (all pieces back to the start),
  *Undo* and *Redo*, copies and pastes positions and games, and opens the settings.
- **The board** is in the middle. Click a piece and then its destination, or
  drag it. Dots mark the legal moves. You can move either colour at any time.
- **Below the board** you see whose turn it is, and there are the buttons *Flip
  board* and *Edit board*.
- **The bar to the left of it** shows who is better: the more white, the better
  for White.
- **At the top right** is what the engine thinks: the evaluation, the search depth
  and the best moves with their expected continuation. Click a move in this list
  to play it, or just point at it to see it on the board. Point at the search
  depth for more figures.
- **At the bottom right** is the whole game, with arrows to go through it. Click a
  move to go there. Right-click it to delete it and all moves after it. The box
  *Game review* is there as well.

A green arrow shows the best move. The engine only recommends. It never moves by
itself unless you turn on *Auto respond*.

Evaluations are given from White's point of view in pawns: `+0.50` means that
White is better by half a pawn, `M5` that White mates in five moves, `−M5` that
Black does.

**Undo** takes the last move back as if it had never been played, which is good after a
misclick. It undoes everything else as well, even *Reset* or a pasted game. **Redo**
brings back what was taken back. The arrows next to the moves are something else:
they only look at an earlier or later position and do not change the game.

The game is always one straight line. If you go back and play something else, the new
move replaces what came after it, and *Undo* brings that back. If you move the same
side twice, Ferrum notes a pass (`--`) in between.

When a king is mated, it falls over, and the other one gets a crown. The top right
says who has won, or why the game is a draw.

**Play Best Move** plays the best move found so far for the side whose turn it is, right
away.

## Auto respond

Turn on **Auto respond**, and the engine plays one side by itself: as soon as the
other side has moved, it answers. You make the moves of the other side. They can be
your own, if you play against the engine, or those of somebody else. It is always off
when Ferrum starts. Below the switch, and before turning it on, you choose

- which side the engine plays. With *Both* it plays against itself.
- how long it thinks: for a certain time, or until it is sure, which takes a minute
  at most.
- whether to **show best moves for both** sides. If not, the engine keeps to itself
  what it would play for the other side, and the arrow on the board is the move
  that it has just made.

The two sides have to take turns. If the engine's side should play something else,
make that move for it, either while it is still thinking or after going back one
move. *Undo* takes back the engine's move together with the one before it.

Keep in mind that chess websites and tournaments forbid help from an engine in games
against other people.

## Game review

Tick **Game review**, and every move is judged as soon as it is played, no matter who
plays it. A game that you paste is reviewed from beginning to end. A small second engine
does this in the background.

- The graph shows the course of the game: the more white, the better for White. Click it
  to go to a move. Next to it stands how accurate both sides were.
- Below it are two boxes. **Played** is the last move and what it was worth, **Best move**
  what would have been better. Point at the second one to see it on the board.
- The same marks appear on the board and in the list of moves:

| | |
| --- | --- |
| `!!` teal | Brilliant, see below |
| star, green | The best move |
| check mark, grey | Good, hardly any worse than the best move |
| `?!` yellow | Inaccuracy: 5 to 10 % of the chances to win are gone |
| `?` orange | Mistake: 10 to 20 % |
| `??` red | Blunder: more than 20 % |

The chances to win and the accuracy are calculated as on Lichess, the limits are those of
Chess.com. The numbers will not be exactly the same, because another engine is at work.

## Brilliant moves

Tick **Brilliant moves**, next to *Play Best Move*, and the engine goes for sacrifices. That
works everywhere: in the list of best moves, for *Play Best Move* and for *Auto respond*.

A brilliant move really loses something: the opponent takes a piece, or a rook for a lesser
piece, and it does not come back with the next moves, perhaps never. What it was good for
shows later, in a checkmate, a fork or something better that is won. Giving a knight to
take the queen with the next move does not count.

- In the list of best moves, a sacrifice is teal and has the mark `!!`. It then comes
  first, even if another move is slightly better.
- A move that was played gets its `!!` right away if the opponent will almost certainly take
  what it offers, otherwise at the moment when that happens. There is a sound for it.

The engine still plays to win. A sacrifice has to be as good as its best move, or nearly.
When it plays by itself and there is none, it also looks ahead for later ones: among moves
that are practically equal, it prefers those that make it likely that the opponent allows a
sacrifice. In a game that is already won it does not show off, unless the sacrifice is the
best move anyway or leads to something that one can see, such as a checkmate. Against
somebody who hardly makes any mistakes it becomes careful.

Do not expect one in every game: it takes a position that allows it, and often a mistake by
the other side.

## Setting up a position

**Edit board** (or the key `E`) turns off all rules, at any time and also in the
middle of a game:

- Drag pieces from the palette onto the board, or select one and click squares.
- Drag pieces to any square, or off the board to remove them. A right-click
  empties a square.
- Clear the board or go back to the starting position.
- Choose the side to move, castling rights and the en passant square.
- Type or paste a position as FEN.
- *Undo* at the top takes back the last step, and *Discard changes* all of them.

Every arrangement is allowed, however strange. If the engine cannot analyse it, the
panel says why. The bar next to the board already shows the evaluation while you
work; press **Done** to see the recommended moves. Impossible positions are kept
as well; they just cannot be analysed.

## Copying and pasting positions and games

Chess programs and websites exchange positions as a line of text called FEN, and
whole games as text called PGN.

- **Copy FEN** copies the position on the board, **Copy PGN** the whole game with
  its comments.
- **Paste** takes either of them. If the text contains several games, you choose
  one from a list. Of a game with variations only the main line is kept. If a game
  contains a mistake, everything before it is loaded and the mistake is explained.

If Ferrum is installed, you can also open a PGN file with it from the file manager. On
Windows, and on Linux with X11, a PGN or FEN file can be dropped onto the window. With
Wayland, which most Linux desktops use today, that does not work yet.

There is no need to save your game: it is back when you start Ferrum the next
time, as is the size of the window. To keep a game for good, copy its PGN into a
text file.

PGN cannot describe a board that was rearranged in the middle of a game. *Copy
PGN* then copies the part of the game that you are looking at.

## Settings

The button at the top right opens the settings. What concerns only the current
game is in the main window instead.

- **Board colours**, **Pieces** and what is shown on the board: letters and
  numbers at the edge, dots for the legal moves, the arrow for the best move, and
  whether pieces glide to their squares.
- **Sound** can be turned off and made louder or quieter. There are different
  sounds for a move, a capture, castling, check, a brilliant move, the beginning
  of a game, and for winning, losing and a draw.
- **Power** decides how much of the computer the engine may use. *Medium* is
  strong and leaves the computer pleasant to use. *High* is the strongest, but
  makes it warm. *Low* is quiet and saves the battery. With *Custom* you set the
  number of threads, the memory and a depth limit yourself. No level takes so
  much that other programs grind to a halt, and the engine takes less memory if
  the computer has little left.
- **Analyse for** limits the analysis of each position, which saves battery.
  *Continue* at the top right goes on without a limit.
- **Show** sets the number of best moves in the list. Each additional one costs
  some strength.

Settings and the last game are stored here:

| | Settings | Last game |
| --- | --- | --- |
| Linux | `~/.config/ferrum` | `~/.local/share/ferrum` |
| Windows | `%APPDATA%\Ferrum\config` | `%APPDATA%\Ferrum\data` |

## Keys

| Key | Action |
| --- | --- |
| Left, Right | Previous, next move |
| Up, Down or Home, End | First, last position |
| Space | Play the best move |
| A | Start or stop the analysis |
| E | Edit the board, and again when done |
| F | Flip the board |
| Ctrl+Z, Ctrl+Y | Undo, redo |
| Ctrl+C | Copy the position as FEN |
| Ctrl+V | Paste a FEN or a whole PGN |
| Ctrl+N | Reset |

## The engine in other programs

`ferrum-uci` is the engine alone. It speaks the UCI protocol, so chess programs
such as Cute Chess, Arena or Banksia can use it as an additional engine. It
offers the options `Hash`, `Threads`, `MultiPV`, `Move Overhead` and `Brilliant`.
Pondering (thinking on the opponent's time) is not supported.

## If something does not work

- **The window stays black or does not open.** Update the graphics driver, or
  start Ferrum with the environment variable `FERRUM_RENDERER` set to `opengl`
  or `gpu`. These are two different ways to draw the window.
- **There is no sound on Linux.** Ferrum uses the ALSA library, which most
  desktops have. On Debian and Ubuntu it is in the package `libasound2t64` or
  `libasound2`. If the sound server is PipeWire, `pipewire-alsa` is needed too.
