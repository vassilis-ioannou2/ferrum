# The Ferrum engine

The engine lives in `crates/engine` and is written entirely for this project. It
uses only the chess rules from `crates/core`. No other engine, opening book or
endgame database is involved, neither at run time nor in training.

## How it thinks

**Search.** Ferrum looks ahead with a principal variation search (alpha-beta with
null windows), deepening step by step until time, depth or node limits end it.
What makes it reach a useful depth is leaving out what does not matter:

- a lock-free hash table shared by all threads
- moves in a promising order: hash move, winning captures, then quiet moves
  ranked by what worked before (histories by move and threats, by pawn structure
  and by the preceding moves), then losing captures
- less depth for late moves, more for moves without an alternative (singular
  extensions)
- pruning by null move, reverse futility, razoring, ProbCut, futility, history
  and static exchange evaluation
- a quiescence search, so that only quiet positions are evaluated
- several threads searching the same position together through the hash table;
  they vote on the best move at the end

**Evaluation.** A small neural network looks at the board from both sides. The
input is which piece stands where, with separate weights for different places
of the own king. A move changes only a few inputs, so the first layer is updated
instead of recomputed. Its numbers are multiplied in pairs, and two small layers turn
the products into a score. There are eight sets of these small layers for different
numbers of pieces on the board. The search also learns while it runs how far the network
is usually off in positions with a similar structure, and corrects for it.

Against a bare king the engine does not ask the network. It knows how to drive
the king to the edge or the right corner. It also knows endings that cannot be won
although one side is ahead: pawns at the edge of the board, if the king is in the
corner they are heading for and no bishop can drive it out. King and pawn against king
is solved: when such a position comes up for the first time, the engine works out the
result of all of them, which takes a few milliseconds.

**Any position.** The network was also trained on positions with random armies
and rearranged boards, not only on normal games. So it copes with positions
like nine knights against two queens, as the editor allows.

## Brilliant moves

With the option *Brilliant moves* (`Brilliant` in UCI), the engine goes for sacrifices.
The code is in `crates/engine/src/brilliant/`.

**What counts.** A move is brilliant if it is a sound sacrifice that is accepted:

- The opponent takes a piece, or a rook for a lesser piece. After the next move and its
  reply it is still missing, and after one more it is either still missing or a lot more
  has been won. Checkmate also counts. Exchanges and baits do not.
- The move costs at most about 0.05 points compared to the best other move, and the
  position afterwards is not worse than about equal.
- It was not forced: if the other moves lose as much, a sacrifice only limits the damage.
- In a position that is won anyway it has to be the best move, or one has to be able to see
  what it is good for.

Whether a sacrifice will be accepted is up to the opponent. The engine makes a forecast: it
looks at the most likely replies, plays each of them out and adds up the chances of those
after which something is really lost. If that is nearly certain, the move is called
brilliant at once, otherwise when it happens.

**In an analysis** one thread looks for sacrifices again and again, each time more
thoroughly, while the others go on as usual. If there is one that will probably be
accepted, it is shown before the best move.

**To play a move**, the steps share the time:

1. A normal search finds the best move and what it is worth.
2. A search that only looks at the sacrifices finds out whether one of them is
   nearly as good. Most are hopeless, which does not take long to see. For the others the
   engine makes its forecast.
3. If there is none, the engine sets a trap. It takes the moves that are
   practically equal, guesses the most likely replies and looks what they would
   allow. It also prefers moves that keep the pieces on the board, because
   without them there is nothing to sacrifice.
4. A normal search compares the move that came out with the best one. Only if
   the difference is really small does the engine play it.

How likely mistakes are, the engine learns from the moves that the opponent has made so
far. Against somebody who hardly makes any, it pays less for a sacrifice and does not set
traps.

**What it brings.** Counted are real sacrifices as defined above, by what actually
happened in the games:

| Opponent, positions per move | Mode | Games | Score | Real sacrifices per game |
| --- | --- | --- | --- | --- |
| Simulated club player, 600,000 | off | 100 | 100 % | 0.17 |
| | on | 100 | 100 % | 0.57, in 47 % of the games |
| Equally strong engine, 60,000 | off | 200 | 48.8 % | 0.16 |
| | on | 200 | 45.5 % | 0.28 |

So against much weaker opponents it does not cost anything. Against an opponent of the same strength it
may cost a little; the difference here is within the margin of error. Of the moves that the
engine called brilliant in the games against the club player, 83 % were real ones. To
repeat it:

```
cargo run --release -p ferrum-tools -- brilliant --games 100 --nodes 600000 \
    --judge 600000 --opponent club --seed 6
```

## How strong it is

Measured on 25 December 2026 on a laptop (Ryzen 5 5500U), each engine with one thread,
32 MB of hash memory and 4 seconds per game plus 0.04 per move:

| Opponent | Its CCRL blitz rating | Games | Won, drawn, lost | Elo difference |
| --- | --- | --- | --- | --- |
| Stash 31 | 3208 | 140 | 118, 19, 3 | +403 ±73 |
| Stash 33 | 3273 | 138 | 104, 23, 11 | +284 ±68 |
| Stash 35 | 3345 | 204 | 133, 38, 33 | +186 ±45 |
| Stockfish at full strength | far above all of these | 68 | 4, 14, 50 | −286 ±95 |

Taken at face value, that is about 3500 on this list. It is not an official rating: CCRL
uses other computers and longer games, and few games mean large margins. What can be said:
no human has a chance, and the very strongest engines are still clearly better.

The current network has two more small layers than the one before. That brought
+41 ±18 Elo with the same number of positions per move (1152 games), and +24 ±17 with the
same time (918 games), because it is a little slower.

## Measuring for yourself

`ferrum-tools` contains everything that was used:

```
T="cargo run --release -p ferrum-tools --"

$T bench                       # speed and depth on twelve positions, memory
$T bench --seconds 5 --threads 4 --hash 256
$T perft 6                     # speed of the move generator
```

A match between two versions, or against any other UCI engine:

```
$T openings --out openings.epd --count 5000
$T match --a "old/ferrum-uci" --b "new/ferrum-uci" --openings openings.epd \
    --tc 8+0.08 --games 2000 --concurrency 4
```

Every opening is played twice with colours reversed. The result is given with its
error margin (95 %). A difference smaller than that margin means nothing.

## Training a network

The network is `crates/engine/ferrum.nnue`. To make a new one:

```
$T selfplay --out games.pack --minutes 120 --threads 8
$T train --data games.pack --out new.nnue --millions 400 --threads 8
```

The engine plays against itself from random openings and artificial positions,
searching 600 nodes per move. For each quiet position it stores its own search
result and how the game ended; the network learns to predict a mixture of both.
Several files can be given to `train`, separated by commas.

A network always looks good on the games it was trained on, and going through the
same games more often mostly makes it learn them by heart. Generate a few more that
it does not know, and compare the old and the new network on those:

```
$T selfplay --out unseen.pack --minutes 2 --threads 8
$T validate --data unseen.pack --net crates/engine/ferrum.nnue
$T validate --data unseen.pack --net new.nnue
```

Compare the error for the results. The one for the scores favours the old network,
because it computed them. If the new one is better, copy it to
`crates/engine/ferrum.nnue`, build again and let it play a match against the
previous version. Only the match decides.

The size of the network is set by the constants at the top of
`crates/engine/src/nnue.rs`. After changing them, a new network has to be
trained; the trainer can be built with any file of the right size in place of the
old network.

## Tuning the search

The search has about sixty numeric parameters (`params.rs`). Their values come
from the SPSA method: play many fast games with slightly varied values and
follow what wins.

```
cargo build --release -p ferrum-engine --features tune
$T tune --engine target/release/ferrum-uci --state tune.txt --openings openings.epd \
    --tc nodes=5000 --pairs 20000 --concurrency 8
```

`screen` does the same for a few techniques at once, by switching them on and off
at random and working out the effect of each.
