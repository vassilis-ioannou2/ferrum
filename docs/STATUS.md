# Status

What works, how it was checked, and what is missing. Last updated for version
1.0.1.

## Finished

| Area | State |
| --- | --- |
| Board | Click and drag, legal move dots, last move, check, flip, coordinates, animations, promotion menu |
| End of the game | The mated king falls over, the winner gets a crown, and the result is shown with the reason for a draw |
| Editor | Any arrangement, side to move, castling, en passant, clear, reset, undo of every step, explanation why a position cannot be analysed |
| Analysis | Moves of either side at any time. Automatic and in the background, up to five candidates, continuation, depth, nodes, speed, time, arrow for the best move, evaluation bar |
| Engine moves | On request, right away |
| Auto respond | The engine plays White, Black or both by itself, for a fixed time or until it is sure. The best moves of the other side are shown or hidden |
| Game review | Every move is judged live, with a graph, the accuracy of both sides and the best move in each position |
| Brilliant moves | The engine looks for sound sacrifices with which something is really lost for a while, in every analysis and when it plays by itself. It also sets traps that allow them, but only if that costs next to nothing |
| History | Notation, navigation, undo and redo of everything, including loading another game. The game is always one straight line |
| FEN and PGN | Copy, paste, opening from the file manager, texts with many games, partly damaged games |
| Sound | Nine different ones, with a volume control. They are calculated by the program; no recordings are included |
| Settings | Kept between starts, as is the game on the board. Three levels of power that suit the computer, or own values within safe limits |
| Engine | Multithreaded search, own neural network, UCI program |
| Packages | Linux archive and .deb, Windows ZIP and installer |

## Tested how

| What | How |
| --- | --- |
| Chess rules | Move counts of established perft positions. Comparison with an independent rules library (shakmaty, not part of the program) over 46,000 random games with 8.4 million positions and 190 million moves: legal moves, notation, check, mate and stalemate agreed everywhere. Castling, en passant, promotion, repetition and the fifty-move rule one by one |
| FEN and PGN | Reading, writing and reading back, in the styles of the common websites and programs. More than a million randomly damaged games, positions and stored files |
| Engine | Known mates and best moves, draws, stopping within milliseconds, limits, any number of threads, artificial positions with up to 64 pieces, no overflow in the network, conversations with the UCI program |
| Brilliant moves | Famous sacrifices are found and recognised, ordinary moves are not praised, and no position of a test set is spoilt. Test games against simulated opponents, see [ENGINE.md](ENGINE.md) |
| Application | Simulated mouse and keyboard input against the real interface: moves, editor, undo, automatic answers, review, sounds, end of the game, settings, restart, windows of different sizes |
| Random input | Tens of thousands of random clicks, drags, keys and pasted texts against the interface, and thousands of strange boards and nonsense commands against the engine |
| Linux | The real program on X11 and on Wayland, including moving pieces, clipboard, sound and the message after a crash |
| Windows | See below |

## Not finished or not tested

- **Real Windows computers.** The Windows program was built with a cross compiler
  and tried out under Wine: installing, updating, removing, playing moves, opening
  PGN files, copy and paste, sound, settings, restart, and the message after a crash.
  It has not run on a real Windows 10 or 11 yet. The build with Microsoft's
  compiler, as the README describes it, has not been tried either.
- **Dropping a file onto the window** does not work with Wayland, because the library
  that opens the window cannot do it there. For Windows and X11 it was only tested with
  simulated input.
- **Signed packages.** Windows warns before starting a program from an unknown
  publisher. Avoiding that takes a paid certificate.
- **macOS and ARM processors.** Nothing should stand in the way, but neither has
  been built.
- **No opening book and no endgame tablebases.** Endings with a bare king are
  handled by rules, king and pawn against king is solved completely, and everything
  else is searched.
- **Variations** of a pasted game are left out.
- **Chess960** is not supported.
- **Comments and annotations** from PGN texts are shown and copied, but cannot be
  edited in the application.
- **The interface is in English only.**

## Ideas for later

- More training games and a larger network. Going through the same games more often
  no longer helps.
- Pondering (thinking on the opponent's time) in the UCI program.
