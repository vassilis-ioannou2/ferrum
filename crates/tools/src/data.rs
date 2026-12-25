//! Training positions on disk.
//!
//! Every record is always seen from the side to move: with Black to move, the
//! board is mirrored and the colours are swapped. That halves the number of
//! different positions the network has to learn.
//!
//! In a file, records are stored in blocks and compressed. Neighbours usually
//! are from the same game, a move or two apart, so it is enough to say which
//! squares changed. That takes about nine bytes instead of 32. Blocks are only read
//! when they are needed, so there can be more of them than fit into memory.

use crate::rng::Rng;
use ferrum_core::{Color, Piece, PieceType, Position, Square};
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const RECORD_SIZE: usize = 32;
/// Boards with more pieces than this do not fit into a record.
pub const MAX_PIECES: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(C)]
pub struct Record {
    occupied: u64,
    /// Four bits per piece in square order.
    pieces: [u8; 16],
    /// Search result in centipawns.
    pub score: i16,
    /// Game result: 0 loss, 1 draw, 2 win.
    pub result: u8,
    /// How the game began, see [`crate::selfplay`].
    pub origin: u8,
    pub ply: u16,
    pub halfmove_clock: u8,
    _unused: u8,
}

const _: () = assert!(size_of::<Record>() == RECORD_SIZE);

impl Record {
    /// `score` and the later result are from the point of view of the side to
    /// move. Returns `None` if there are too many pieces.
    pub fn new(pos: &Position, score: i32, origin: u8, ply: usize) -> Option<Record> {
        let count = pos.occupied().count() as usize;
        if count > MAX_PIECES {
            return None;
        }
        let us = pos.turn();
        let mut occupied = pos.occupied().0;
        if us == Color::Black {
            occupied = occupied.swap_bytes();
        }
        let mut pieces = [0; 16];
        let mut rest = occupied;
        let mut i = 0;
        while rest != 0 {
            let sq = Square::new(rest.trailing_zeros() as u8);
            rest &= rest - 1;
            let piece = pos.piece_at(sq.relative_to(us))?;
            let own = piece.color() == us;
            let code = piece.kind().idx() as u8 * 2 + u8::from(!own);
            pieces[i / 2] |= code << (4 * (i % 2));
            i += 1;
        }
        Some(Record {
            occupied,
            pieces,
            score: score.clamp(-32_000, 32_000) as i16,
            result: 1,
            origin,
            ply: ply.min(u16::MAX as usize) as u16,
            halfmove_clock: pos.halfmove_clock().min(255) as u8,
            _unused: 0,
        })
    }

    /// The pieces with their squares. "White" is the side to move.
    #[inline(always)]
    pub fn pieces(&self) -> impl Iterator<Item = (Piece, Square)> + '_ {
        let mut rest = self.occupied;
        let mut i = 0;
        std::iter::from_fn(move || {
            if rest == 0 || i >= MAX_PIECES {
                return None;
            }
            let sq = Square::new(rest.trailing_zeros() as u8);
            rest &= rest - 1;
            let code = self.pieces[i / 2] >> (4 * (i % 2)) & 15;
            i += 1;
            let kind = PieceType::ALL[(code as usize / 2).min(5)];
            let color = if code & 1 == 0 { Color::White } else { Color::Black };
            Some((Piece::new(color, kind), sq))
        })
    }

    pub fn piece_count(&self) -> usize {
        self.occupied.count_ones() as usize
    }

    pub fn to_bytes(self) -> [u8; RECORD_SIZE] {
        let mut out = [0; RECORD_SIZE];
        out[0..8].copy_from_slice(&self.occupied.to_le_bytes());
        out[8..24].copy_from_slice(&self.pieces);
        out[24..26].copy_from_slice(&self.score.to_le_bytes());
        out[26] = self.result;
        out[27] = self.origin;
        out[28..30].copy_from_slice(&self.ply.to_le_bytes());
        out[30] = self.halfmove_clock;
        out
    }

    pub fn from_bytes(b: &[u8; RECORD_SIZE]) -> Record {
        let mut pieces = [0; 16];
        pieces.copy_from_slice(&b[8..24]);
        Record {
            occupied: u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            pieces,
            score: i16::from_le_bytes([b[24], b[25]]),
            result: b[26],
            origin: b[27],
            ply: u16::from_le_bytes([b[28], b[29]]),
            halfmove_clock: b[30],
            _unused: 0,
        }
    }
}

/// Stands for an empty square.
const EMPTY: u8 = 15;
/// More changed squares than this are not worth the trouble.
const MAX_CHANGES: usize = 14;
/// Instead of a number of changes: a whole record follows.
const WHOLE: u8 = 15;

/// The place in a game that has been reached while going through a block.
struct Cursor {
    /// Piece codes as in a record, always seen from the same side.
    board: [u8; 64],
    occupied: u64,
    /// The side to move is the other one.
    flipped: bool,
    record: Record,
}

impl Cursor {
    fn new(record: &Record) -> Cursor {
        let (board, occupied) = Self::view(record, false);
        Cursor { board, occupied, flipped: false, record: *record }
    }

    /// The pieces of a record, on request seen from the other side.
    fn view(record: &Record, flipped: bool) -> ([u8; 64], u64) {
        let (squares, codes) = if flipped { (56, 1) } else { (0, 0) };
        let mut board = [EMPTY; 64];
        let mut rest = record.occupied;
        for i in 0..record.piece_count().min(MAX_PIECES) {
            let sq = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            board[sq ^ squares] = record.pieces[i / 2] >> (4 * (i % 2)) & 15 ^ codes;
        }
        let occupied = if flipped { record.occupied.swap_bytes() } else { record.occupied };
        (board, occupied)
    }

    /// Goes on to the record `plies` later that differs in `changes`.
    fn advance(&mut self, plies: u8, changes: &[(u8, u8)], score: i16) {
        let mut quiet = true;
        for &(sq, code) in changes {
            let before = std::mem::replace(&mut self.board[usize::from(sq)], code);
            // Pawns have the codes 0 and 1.
            quiet &= before > 1 && code > 1 && (before == EMPTY || code == EMPTY);
            let bit = 1 << sq;
            self.occupied = if code == EMPTY { self.occupied & !bit } else { self.occupied | bit };
        }
        let last = self.record;
        let odd = plies % 2 == 1;
        self.flipped ^= odd;

        let (squares, codes) = if self.flipped { (56, 1) } else { (0, 0) };
        let occupied = if self.flipped { self.occupied.swap_bytes() } else { self.occupied };
        let mut pieces = [0; 16];
        let mut rest = occupied;
        for i in 0..(occupied.count_ones() as usize).min(MAX_PIECES) {
            let sq = rest.trailing_zeros() as usize;
            rest &= rest - 1;
            pieces[i / 2] |= (self.board[sq ^ squares] ^ codes) << (4 * (i % 2));
        }
        self.record = Record {
            occupied,
            pieces,
            score,
            result: if odd { 2 - last.result.min(2) } else { last.result },
            ply: last.ply.wrapping_add(u16::from(plies)),
            halfmove_clock: if quiet { last.halfmove_clock.saturating_add(plies) } else { 0 },
            ..last
        };
    }
}

/// Consecutive records in compressed form.
///
/// For each record, there is a byte with the number of changed squares in the
/// lower four bits and the number of plies since the last record in the next
/// three. The score follows, then two bytes for every changed square: its number
/// in six bits, and what is on it now. If the highest bit of the first byte is
/// set, the halfmove clock is not what one would expect and comes last.
pub struct Block {
    bytes: Box<[u8]>,
    count: usize,
}

impl Block {
    /// Records in a full block.
    pub const SIZE: usize = 1 << 14;
    /// Bytes in front of a block that say how large it is.
    const HEAD: u64 = 8;

    pub fn pack(records: &[Record]) -> Block {
        let mut bytes = Vec::with_capacity(records.len() * 12);
        let mut cursor: Option<Cursor> = None;
        for record in records {
            let small =
                cursor.as_mut().is_some_and(|c| Self::pack_difference(record, c, &mut bytes));
            if !small {
                bytes.push(WHOLE);
                bytes.extend(record.to_bytes());
                cursor = Some(Cursor::new(record));
            }
        }
        Block { bytes: bytes.into(), count: records.len() }
    }

    /// Returns false, without having done anything, if the record is not a
    /// continuation of the same game.
    fn pack_difference(record: &Record, cursor: &mut Cursor, bytes: &mut Vec<u8>) -> bool {
        let last = cursor.record;
        let plies = match record.ply.wrapping_sub(last.ply) {
            n @ 1..=7 => n as u8,
            _ => return false,
        };
        let (board, _) = Cursor::view(record, cursor.flipped ^ (plies % 2 == 1));
        let mut changes = [(0, 0); MAX_CHANGES];
        let mut count = 0;
        for (sq, (now, before)) in board.iter().zip(&cursor.board).enumerate() {
            if now != before {
                if count == MAX_CHANGES {
                    return false;
                }
                changes[count] = (sq as u8, *now);
                count += 1;
            }
        }
        let changes = &changes[..count];
        let (before_board, before_occupied, before_flipped) =
            (cursor.board, cursor.occupied, cursor.flipped);
        cursor.advance(plies, changes, record.score);
        let clock = cursor.record.halfmove_clock;
        cursor.record.halfmove_clock = record.halfmove_clock;
        if cursor.record != *record {
            *cursor = Cursor {
                board: before_board,
                occupied: before_occupied,
                flipped: before_flipped,
                record: last,
            };
            return false;
        }
        let surprise = clock != record.halfmove_clock;
        bytes.push(count as u8 | plies << 4 | u8::from(surprise) << 7);
        bytes.extend(record.score.to_le_bytes());
        for (sq, code) in changes {
            bytes.extend([*sq, *code]);
        }
        if surprise {
            bytes.push(record.halfmove_clock);
        }
        true
    }

    /// Appends the records to `out`.
    pub fn unpack(&self, out: &mut Vec<Record>) -> io::Result<()> {
        let damaged = || io::Error::other("the file is damaged");
        let mut rest = &*self.bytes;
        let mut take = |n: usize| rest.split_off(..n).ok_or_else(damaged);
        let mut cursor: Option<Cursor> = None;
        out.reserve(self.count);
        for _ in 0..self.count {
            let first = take(1)?[0];
            if first == WHOLE {
                let bytes = take(RECORD_SIZE)?.try_into().expect("the length is right");
                let new = Cursor::new(&Record::from_bytes(bytes));
                out.push(new.record);
                cursor = Some(new);
                continue;
            }
            let cursor = cursor.as_mut().ok_or_else(damaged)?;
            let score = take(2)?;
            let mut changes = [(0, 0); MAX_CHANGES];
            let count = usize::from(first & 15);
            if count > MAX_CHANGES {
                return Err(damaged());
            }
            for (change, bytes) in changes.iter_mut().zip(take(2 * count)?.as_chunks::<2>().0) {
                *change = (bytes[0] & 63, bytes[1] & 15);
            }
            let score = i16::from_le_bytes([score[0], score[1]]);
            cursor.advance(first >> 4 & 7, &changes[..count], score);
            if first >> 7 != 0 {
                cursor.record.halfmove_clock = take(1)?[0];
            }
            out.push(cursor.record);
        }
        Ok(())
    }

    fn write(&self, to: &mut impl Write) -> io::Result<()> {
        to.write_all(&(self.count as u32).to_le_bytes())?;
        to.write_all(&(self.bytes.len() as u32).to_le_bytes())?;
        to.write_all(&self.bytes)
    }

    /// Number of records and of bytes in the next block, or nothing at the end of
    /// the file.
    fn read_head(from: &mut impl Read) -> io::Result<Option<(usize, usize)>> {
        let mut head = [0; Self::HEAD as usize];
        match from.read_exact(&mut head) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            result => result?,
        }
        let number = |i: usize| u32::from_le_bytes(std::array::from_fn(|n| head[i + n]));
        let (count, length) = (number(0) as usize, number(4) as usize);
        if count > Self::SIZE || length > Self::SIZE * (RECORD_SIZE + 1) {
            return Err(io::Error::other("this is not a file with training positions"));
        }
        Ok(Some((count, length)))
    }

    /// The next block of a file. The end of a file that was not completely
    /// written is ignored.
    fn read(from: &mut impl Read) -> io::Result<Option<Block>> {
        let Some((count, length)) = Self::read_head(from)? else { return Ok(None) };
        let mut bytes = vec![0; length];
        match from.read_exact(&mut bytes) {
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
            result => result.map(|()| Some(Block { bytes: bytes.into(), count })),
        }
    }
}

/// A block that is still in its file.
pub struct StoredBlock {
    file: Arc<Mutex<File>>,
    start: u64,
    count: usize,
}

impl StoredBlock {
    pub fn len(&self) -> usize {
        self.count
    }

    /// Reads the block and appends its records.
    pub fn unpack(&self, out: &mut Vec<Record>) -> io::Result<()> {
        let block = {
            let mut file = self.file.lock().expect("no thread has panicked");
            file.seek(SeekFrom::Start(self.start))?;
            Block::read(&mut *file)?
        };
        block.ok_or_else(|| io::Error::other("the file has become shorter"))?.unpack(out)
    }
}

/// All blocks of a file.
pub fn open(path: &Path) -> io::Result<Vec<StoredBlock>> {
    let mut reader = File::open(path)?;
    let file = Arc::new(Mutex::new(File::open(path)?));
    let end = reader.metadata()?.len();
    let mut blocks = Vec::new();
    let mut start = 0;
    while let Some((count, length)) = Block::read_head(&mut reader)? {
        let next = start + Block::HEAD + length as u64;
        if next > end {
            break;
        }
        blocks.push(StoredBlock { file: file.clone(), start, count });
        start = reader.seek(SeekFrom::Start(next))?;
    }
    Ok(blocks)
}

/// Adds records to a file.
pub struct Writer {
    file: BufWriter<File>,
    waiting: Vec<Record>,
}

impl Writer {
    /// Continues the file if there is one.
    pub fn open(path: &Path) -> io::Result<Writer> {
        let mut file =
            OpenOptions::new().create(true).truncate(false).read(true).write(true).open(path)?;
        let mut end = 0;
        while let Some(block) = Block::read(&mut file)? {
            end += Block::HEAD + block.bytes.len() as u64;
        }
        file.set_len(end)?;
        file.seek(SeekFrom::Start(end))?;
        Ok(Writer { file: BufWriter::new(file), waiting: Vec::new() })
    }

    pub fn add(&mut self, records: &[Record]) -> io::Result<()> {
        self.waiting.extend_from_slice(records);
        while self.waiting.len() >= Block::SIZE {
            let rest = self.waiting.split_off(Block::SIZE);
            Block::pack(&self.waiting).write(&mut self.file)?;
            self.file.flush()?;
            self.waiting = rest;
        }
        Ok(())
    }

    /// Writes what is left.
    pub fn finish(mut self) -> io::Result<()> {
        if !self.waiting.is_empty() {
            Block::pack(&self.waiting).write(&mut self.file)?;
        }
        self.file.flush()
    }
}

/// Hands out the records of many blocks in random order, again and again.
///
/// Records of the same game are similar and should not come together. So blocks
/// are unpacked in random order into a large buffer, and records are drawn from
/// that.
pub struct Mixer {
    blocks: Vec<StoredBlock>,
    /// How many of the blocks have been used in the current pass.
    used: usize,
    buffer: Vec<Record>,
    buffer_size: usize,
    rng: Rng,
}

impl Mixer {
    pub fn new(blocks: Vec<StoredBlock>, buffer_size: usize, rng: Rng) -> io::Result<Mixer> {
        let mut mixer = Mixer { used: blocks.len(), blocks, buffer: Vec::new(), buffer_size, rng };
        if mixer.len() == 0 {
            return Err(io::Error::other("there are too few positions"));
        }
        mixer.buffer_size = buffer_size.min(mixer.len());
        Ok(mixer)
    }

    /// Number of different records.
    pub fn len(&self) -> usize {
        self.blocks.iter().map(StoredBlock::len).sum()
    }

    pub fn take(&mut self, count: usize) -> io::Result<Vec<Record>> {
        while self.buffer.len() < self.buffer_size.max(count) {
            if self.used == self.blocks.len() {
                self.rng.shuffle(&mut self.blocks);
                self.used = 0;
            }
            self.blocks[self.used].unpack(&mut self.buffer)?;
            self.used += 1;
        }
        let rest = self.buffer.len() - count;
        for i in (rest..self.buffer.len()).rev() {
            self.buffer.swap(i, self.rng.below(i + 1));
        }
        Ok(self.buffer.split_off(rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records of random games, with gaps as in real files.
    fn games(rng: &mut Rng, count: usize) -> Vec<Record> {
        let mut records = Vec::new();
        while records.len() < count {
            let Some(mut pos) = crate::openings::random_position(rng, 6) else { continue };
            let (origin, winner) = (rng.below(4) as u8, rng.below(3));
            for ply in 0..120 {
                let moves = pos.legal_moves();
                if moves.is_empty() {
                    break;
                }
                if rng.below(4) > 0 {
                    let score = rng.below(3000) as i32 - 1500;
                    let mut record = Record::new(&pos, score, origin, ply).unwrap();
                    record.result = match winner {
                        2 => 1,
                        side if side == pos.turn().idx() => 2,
                        _ => 0,
                    };
                    records.push(record);
                }
                pos.play(moves[rng.below(moves.len())]);
            }
        }
        records.truncate(count);
        records
    }

    #[test]
    fn compression_loses_nothing() {
        let mut rng = Rng::new(8);
        let mut records = games(&mut rng, 20_000);
        // Things that never follow each other in a game must not break it.
        for _ in 0..200 {
            let i = rng.below(records.len());
            let j = rng.below(records.len());
            records.swap(i, j);
            records[i].halfmove_clock = rng.below(256) as u8;
            records[j].ply = rng.below(1 << 16) as u16;
        }
        let block = Block::pack(&records);
        assert!(block.bytes.len() < records.len() * 13, "{} bytes", block.bytes.len());
        let mut seen = Vec::new();
        block.unpack(&mut seen).unwrap();
        assert!(seen == records);

        // Damaged files are recognised or give nonsense, but do no harm.
        for _ in 0..300 {
            let mut bytes = block.bytes[..2000].to_vec();
            bytes[rng.below(2000)] = rng.below(256) as u8;
            let _ = Block { bytes: bytes.into(), count: 400 }.unpack(&mut Vec::new());
        }
    }

    #[test]
    fn files_can_be_continued() {
        let path = std::env::temp_dir().join(format!("ferrum-writer-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut rng = Rng::new(2);
        let records = games(&mut rng, Block::SIZE * 2 + 700);
        let (first, second) = records.split_at(Block::SIZE + 500);
        let mut writer = Writer::open(&path).unwrap();
        first.chunks(70).for_each(|part| writer.add(part).unwrap());
        writer.finish().unwrap();
        // The computer was switched off in the middle of the next block.
        let mut file = OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&[9, 0, 0, 0, 200, 0, 0, 0, 1, 2, 3]).unwrap();
        let mut writer = Writer::open(&path).unwrap();
        writer.add(second).unwrap();
        writer.finish().unwrap();

        let mut seen = Vec::new();
        for block in open(&path).unwrap() {
            block.unpack(&mut seen).unwrap();
        }
        std::fs::write(&path, [255; 100]).unwrap();
        assert!(open(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(seen == records);
    }

    #[test]
    fn mixing_visits_everything_equally_often() {
        let record = |id: usize| Record { ply: id as u16, ..Record::default() };
        let path = std::env::temp_dir().join(format!("ferrum-mixer-{}", std::process::id()));
        let mut file = File::create(&path).unwrap();
        for b in 0..24 {
            let records: Vec<Record> = (0..8).map(|i| record(b * 8 + i)).collect();
            Block::pack(&records).write(&mut file).unwrap();
        }
        let mut mixer = Mixer::new(open(&path).unwrap(), 64, Rng::new(4)).unwrap();
        assert_eq!(mixer.len(), 24 * 8);
        let mut seen = vec![0; 24 * 8];
        let mut in_order = 0;
        let mut last = 0;
        for _ in 0..24 * 8 {
            for record in mixer.take(10).unwrap() {
                seen[record.ply as usize] += 1;
                in_order += usize::from(record.ply == last + 1);
                last = record.ply;
            }
        }
        std::fs::remove_file(&path).unwrap();
        // Ten times through everything, except for what is still in the buffer.
        assert!(seen.iter().all(|n| (8..=11).contains(n)), "{seen:?}");
        assert!(in_order < 100, "{in_order} neighbours stayed together");
    }

    #[test]
    fn records_describe_the_position_from_the_mover_s_side() {
        for fen in [
            ferrum_core::START_FEN,
            "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R b KQkq - 0 1",
            "8/2p5/3p4/KP5r/1R3p1k/8/4P1P1/8 b - - 3 1",
        ] {
            let pos = Position::from_fen(fen).unwrap();
            let mut record = Record::new(&pos, -123, 3, 40).unwrap();
            record.result = 2;
            assert_eq!(Record::from_bytes(&record.to_bytes()), record);
            // White is the mover in a record, so mirroring a position with
            // Black to move must give exactly the same pieces.
            let seen = if pos.turn() == Color::Black { pos.color_flipped() } else { pos };
            let mut n = 0;
            for (piece, sq) in record.pieces() {
                assert_eq!(seen.piece_at(sq), Some(piece), "{fen} {sq}");
                n += 1;
            }
            assert_eq!(n, pos.occupied().count());
        }
    }
}
