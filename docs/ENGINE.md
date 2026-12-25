# The engine

Ferrum's engine was written from scratch for this program. It uses only the chess rules from
`crates/core`. There is no other engine, no opening book and no endgame database in it, and none
was used to train it.

- [How strong it is](#how-strong-it-is)
- [How it thinks](#how-it-thinks)
- [How it learned chess](#how-it-learned-chess)
- [Where the ideas come from](#where-the-ideas-come-from)
- [Brilliant moves](#brilliant-moves)
- [Try it yourself](#try-it-yourself)

## How strong it is

Measured in December 2026 with version 1.1.0 on a laptop (Ryzen 5 5500U), each engine with one
thread, 32 MB of hash memory and 4 seconds per game plus 0.04 per move:

| Opponent | Its CCRL blitz rating | Games | Won, drawn, lost | Elo difference |
| --- | --- | --- | --- | --- |
| Stash 35 | 3345 | 186 | 151, 25, 10 | +344 ±66 |
| Stockfish at full strength | far above that | 128 | 11, 29, 88 | −242 ±53 |

Taken at face value, the result against Stash means more than 3600 on this list. It is not an
official rating: CCRL uses other computers and longer games, in which such differences are usually
smaller, and few games mean large margins. What can be said is that no human has a chance, and that
the very strongest engines are still clearly better.

Against version 1.0.1 it is ahead by 113 Elo (±28, 340 games with 2 seconds plus 0.02 per move).

## How it thinks

**Search.** The engine looks ahead with a principal variation search (alpha-beta with null
windows) and goes one step deeper each time, until the time is up. It reaches a useful depth
because it leaves out what does not matter:

- It remembers the positions it has seen in a hash table, which all threads share.
- It tries promising moves first: the best one known, winning captures, then quiet moves by
  what worked before, then losing captures.
- It looks less deeply at late moves, and more deeply at moves without an alternative (singular
  extensions).
- It skips what cannot change the result: null move, reverse futility, ProbCut, futility,
  history and static exchange evaluation.
- It plays out captures before it judges a position (quiescence search).

How much is skipped and how much less deeply late moves are searched depends on 73 numbers. They
were found by playing 50,000 fast games with slightly different settings, and then checked in
games with more time.

At the end, the threads vote on the best move.

**Evaluation.** A small neural network judges the positions. Its input is which piece stands
where, seen from both sides, with separate weights for different places of the own king. A move
changes only a few inputs, so the first layer is updated and not computed again. Its numbers are
multiplied in pairs, and two small layers turn the products into a score. There are eight sets of
these small layers, for different numbers of pieces on the board. While it searches, the engine
also learns how far the network is usually off in similar positions, and corrects for it.

**Endings.** Against a bare king, the engine knows how to force checkmate, and which endings
cannot be won although one side is ahead. Two endings are solved: a single pawn, and bishop and
knight, which is the hardest of them and takes up to 33 moves. When it starts, the engine works
out all of their positions, in about a tenth of a second.

## How it learned chess

The engine played about a million fast games against itself, from random openings and from
artificial positions. For each quiet position, it stored what its search said and how the game
ended. From 89 million of these positions, the network learned to see at a glance what the search
had to work out. How the games ended counts too, but only a little.

The games were played in seven rounds, each with the stronger engine that came out of the one
before. In the end, the strongest one judged the positions of the first rounds again.

Some of the positions had random armies or shuffled boards. That is why the engine also copes with
nine knights against two queens, or whatever else you build in the editor.

## Where the ideas come from

All of the code was written for Ferrum, and what the network knows comes from Ferrum's own games.
But few of the methods are new. Chess programmers have worked them out over decades and shared
them:

- **Search**: the methods named above are common in strong engines. In many details, Ferrum
  follows what is known from Stockfish, and a few small formulas are practically the same.
- **Repetitions**: Marcel van Kervinck had the idea how to see them one move ahead.
- **Evaluation**: networks that are updated with every move (NNUE) were invented by Yu Nasu for
  shogi, the Japanese chess. Weights that depend on the king, numbers multiplied in pairs and
  sets for the number of pieces are known from Stockfish.
- **Learning**: the network learns with the Adam method. The settings of the search were found
  with a method called SPSA, which the developers of Stockfish use as well.

How the engine finds brilliant moves was worked out for Ferrum.

## Brilliant moves

With *Brilliant moves* (`Brilliant` in UCI), the engine goes for sacrifices.

**What counts.** A move is brilliant if it is a sound sacrifice that is accepted:

- The opponent takes a piece, or a rook for a lesser piece. After the next move and its reply it
  is still missing, and after one more it is either still missing or a lot more has been won.
  Checkmate also counts. Exchanges and baits do not.
- The move costs at most about 0.05 points compared to the best other move, and the position
  afterwards is not worse than about equal.
- It was not forced. If the other moves lose as much, a sacrifice only limits the damage.
- In a position that is won anyway, it has to be the best move, or one has to be able to see what
  it is good for.

Whether a sacrifice will be accepted is up to the opponent. So the engine makes a forecast: it
plays out the most likely replies and adds up the chances of those after which something is really
lost. If that is nearly certain, the move is called brilliant at once, otherwise when it happens.

**How it finds them.** While it analyses, one thread looks for sacrifices again and again, each
time more thoroughly. When it has to move, it shares the time:

1. It finds the best move and what it is worth.
2. It looks at the sacrifices only. If one is nearly as good, it makes its forecast.
3. If there is none, it sets a trap: among the moves that are practically equal, it prefers those
   after which the likely replies allow a sacrifice.
4. It compares the chosen move with the best one, and plays it only if the difference is really
   small.

How likely mistakes are, it learns from the moves of the opponent. Against somebody who hardly
makes any, it risks less and sets no traps.

**What it brings.** Counted are real sacrifices as defined above, by what happened in the games:

| Opponent, positions per move | Mode | Games | Score | Real sacrifices per game |
| --- | --- | --- | --- | --- |
| Simulated club player, 600,000 | off | 100 | 100 % | 0.15 |
| | on | 100 | 100 % | 0.61, in 44 % of the games |
| Equally strong engine, 60,000 | off | 200 | 48.0 % | 0.12 |
| | on | 200 | 43.0 % | 0.23, in 20 % of the games |

So it costs nothing against much weaker opponents. Against an equally strong one it probably costs
a little: 5 points in 100 games, which is also about the margin of error.

## Try it yourself

`ferrum-tools` contains everything that was used to measure and train the engine. Without a
command it lists what it can do.

```
T="cargo run --release -p ferrum-tools --"

# Speed and depth on this computer
$T bench

# A match against any other UCI engine
$T openings --out openings.epd --count 5000
$T match --a target/release/ferrum-uci --b other-engine --openings openings.epd \
    --tc 8+0.08 --games 1000 --concurrency 4

# A new network: play, train, and compare it with the old one on games it does not know
$T selfplay --out games.pack --minutes 120 --threads 8
$T selfplay --out unseen.pack --minutes 2 --threads 8
$T train --data games.pack --out new.nnue --millions 400 --threads 8
$T validate --data unseen.pack --net new.nnue
```

The result of a match comes with its margin of error (95 %). A difference smaller than that means
nothing. The network in use is `crates/engine/ferrum.nnue`.
