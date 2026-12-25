//! Trains the evaluation network on the CPU.
//!
//! Plain stochastic gradient descent with the Adam rule. The network is small
//! and its input sparse, so no machine learning framework is needed.
//!
//! What takes the time is not the arithmetic but moving weights between memory
//! and processor. That is why the neurons of the first layer are divided into
//! blocks whose weights fit into the cache of one processor core. A thread takes
//! a block and works out what it contributes to the second layer, for all positions
//! of a batch. The layers after that are small. When it is known how the second one
//! should have been different, a thread takes the block again, finds the gradients
//! and changes the weights. No other thread needs them.

use crate::args::{Args, fail};
use crate::data::{self, Block as DataBlock, MAX_PIECES, Mixer, Record, StoredBlock};
use crate::rng::Rng;
use ferrum_core::{Color, PieceType, Square};
use ferrum_engine::nnue::{
    FEATURE_UNIT, HIDDEN, Head as EngineHead, INPUTS, KING_BUCKETS, NETWORK_BYTES, OUTPUT_BUCKETS,
    PRODUCT_UNIT, PRODUCTS, SECOND, SECOND_UNIT, THIRD, View, WEIGHT_LIMIT, output_bucket,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Barrier, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::Instant;

/// Neurons of the first layer that are worked on together.
const BLOCK: usize = 32;
const BLOCKS: usize = HIDDEN / BLOCK;
/// Vectors of eight numbers in a block.
const LANES: usize = BLOCK / 8;
/// The first half of the neurons of a block is multiplied with the second half.
const HALF: usize = LANES / 2;
const _: () = assert!(HIDDEN.is_multiple_of(BLOCK) && BLOCK.is_multiple_of(16));
const _: () = assert!(THIRD == BLOCK && SECOND < BLOCK, "a row has to hold them");
/// Positions that are prepared and compared together.
const PORTION: usize = 1024;
/// About how many positions are only used for measuring the error.
const HELD_OUT: usize = 400_000;

/// Input weights that all king buckets have in common. They only exist during
/// training and are part of the weights of every bucket. What holds wherever the
/// king is can be learned from all positions that way, and each bucket only has
/// to learn how it differs.
const SHARED: usize = INPUTS / KING_BUCKETS;

/// Number of weights in the network.
const NET: usize = (INPUTS + 1) * HIDDEN
    + OUTPUT_BUCKETS * ((2 * PRODUCTS + 1) * SECOND + (2 * SECOND + 2) * THIRD + 1);

/// One number for each neuron of a block, or of the third layer.
#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Row([f32; BLOCK]);

const ZERO: Row = Row([0.0; BLOCK]);

impl Row {
    #[inline(always)]
    fn load<V: Vector>(&self) -> [V; LANES] {
        let lanes = self.0.as_chunks::<8>().0;
        std::array::from_fn(|i| V::load(&lanes[i]))
    }

    #[inline(always)]
    fn store<V: Vector>(&mut self, values: [V; LANES]) {
        for (lane, value) in self.0.as_chunks_mut::<8>().0.iter_mut().zip(values) {
            value.store(lane);
        }
    }
}

/// Eight numbers that are processed at once.
trait Vector: Copy {
    fn load(from: &[f32; 8]) -> Self;
    fn store(self, to: &mut [f32; 8]);
    fn all(x: f32) -> Self;
    fn plus(self, other: Self) -> Self;
    fn minus(self, other: Self) -> Self;
    fn times(self, other: Self) -> Self;
    fn over(self, other: Self) -> Self;
    fn root(self) -> Self;
    fn clamp(self, low: f32, high: f32) -> Self;
    /// `self` where `x` is between 0 and 1, otherwise 0.
    fn where_inside(self, x: Self) -> Self;

    #[inline(always)]
    fn sum(self) -> f32 {
        let mut x = [0.0; 8];
        self.store(&mut x);
        ((x[0] + x[1]) + (x[2] + x[3])) + ((x[4] + x[5]) + (x[6] + x[7]))
    }
}

impl Vector for [f32; 8] {
    #[inline(always)]
    fn load(from: &[f32; 8]) -> Self {
        *from
    }
    #[inline(always)]
    fn store(self, to: &mut [f32; 8]) {
        *to = self;
    }
    #[inline(always)]
    fn all(x: f32) -> Self {
        [x; 8]
    }
    #[inline(always)]
    fn plus(self, other: Self) -> Self {
        std::array::from_fn(|i| self[i] + other[i])
    }
    #[inline(always)]
    fn minus(self, other: Self) -> Self {
        std::array::from_fn(|i| self[i] - other[i])
    }
    #[inline(always)]
    fn times(self, other: Self) -> Self {
        std::array::from_fn(|i| self[i] * other[i])
    }
    #[inline(always)]
    fn over(self, other: Self) -> Self {
        std::array::from_fn(|i| self[i] / other[i])
    }
    #[inline(always)]
    fn root(self) -> Self {
        self.map(f32::sqrt)
    }
    #[inline(always)]
    fn clamp(self, low: f32, high: f32) -> Self {
        self.map(|x| x.clamp(low, high))
    }
    #[inline(always)]
    fn where_inside(self, x: Self) -> Self {
        std::array::from_fn(|i| if x[i] > 0.0 && x[i] < 1.0 { self[i] } else { 0.0 })
    }
}

/// How the training target is made from the search score and the game result.
#[derive(Clone, Copy)]
struct Target {
    /// Weight of the game result, the rest is the search score.
    result_share: f32,
    /// The score at which the expected result is 1 / (1 + 1/e).
    scale: f32,
    /// The loss is the error to this power. The higher, the more large errors matter.
    power: f32,
}

impl Target {
    #[inline(always)]
    fn of(self, record: &Record) -> f32 {
        let expected = sigmoid(f32::from(record.score) / self.scale);
        expected + self.result_share * (f32::from(record.result) / 2.0 - expected)
    }
}

#[inline(always)]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Active inputs, first as the side to move sees the board, then as the
/// opponent does.
type Active = [[u16; MAX_PIECES]; 2];

fn active_inputs(record: &Record) -> Active {
    let mut kings = [Square::A1; 2];
    for (piece, sq) in record.pieces() {
        if piece.kind() == PieceType::King {
            kings[piece.color().idx()] = sq;
        }
    }
    // In a record, White is always the side to move.
    let views = [View::new(Color::White, kings[0]), View::new(Color::Black, kings[1])];
    let mut active = [[0; MAX_PIECES]; 2];
    for (i, (piece, sq)) in record.pieces().enumerate() {
        for (active, view) in active.iter_mut().zip(views) {
            active[i] = view.input(piece, sq) as u16;
        }
    }
    active
}

/// Some positions of a batch and what does not depend on single neurons of the first
/// layer.
#[derive(Default)]
struct Portion {
    active: Vec<Active>,
    /// How many of the inputs are active.
    counts: Vec<u8>,
    targets: Vec<f32>,
    /// See [`Target::power`].
    power: f32,
    /// What the second layer adds up.
    sums: Vec<[f32; SECOND]>,
    /// How the loss of every position changes with these sums.
    slopes: Vec<[f32; SECOND]>,
    /// The gradients of everything after that.
    heads: Vec<Head>,
    loss: f64,
}

impl Portion {
    fn prepare(&mut self, records: &[Record], target: Target) {
        self.active.clear();
        self.active.extend(records.iter().map(active_inputs));
        self.counts.clear();
        self.counts.extend(records.iter().map(|r| r.piece_count().min(MAX_PIECES) as u8));
        self.targets.clear();
        self.targets.extend(records.iter().map(|r| target.of(r)));
        self.power = target.power;
        self.sums.clear();
        self.sums.resize(records.len(), [0.0; SECOND]);
    }

    /// Adds what a block of neurons contributes to the second layer.
    fn add(&mut self, outputs: &[[f32; SECOND]]) {
        for (sums, parts) in self.sums.iter_mut().zip(outputs) {
            for (sum, part) in sums.iter_mut().zip(parts) {
                *sum += part;
            }
        }
    }

    /// Works out the outputs of the network, compares them with the targets and, on
    /// request, finds out what should have been different.
    #[inline(always)]
    fn compare<V: Vector>(&mut self, heads: &[Head], learn: bool) {
        self.slopes.clear();
        self.loss = 0.0;
        for p in 0..self.counts.len() {
            let bucket = self.bucket(p);
            let (head, sums) = (&heads[bucket], &self.sums[p]);
            let pass = head.forward::<V>(sums);
            let predicted = sigmoid(pass.output);
            let error = predicted - self.targets[p];
            self.loss += f64::from(error.abs().powf(self.power));
            if learn {
                let steepness = self.power * error.abs().powf(self.power - 1.0);
                let slope = steepness.copysign(error) * predicted * (1.0 - predicted);
                self.slopes.push(self.heads[bucket].accumulate(head, &pass, slope));
            }
        }
    }

    #[inline(always)]
    fn bucket(&self, position: usize) -> usize {
        output_bucket(usize::from(self.counts[position]))
    }
}

/// Everything after the second layer has added up what comes from the first, for one
/// output bucket. As with [`Weights`], this may also hold the gradients.
#[derive(Clone)]
struct Head {
    /// By what comes out of the second layer: first the numbers, then their squares.
    third: [Row; 2 * SECOND],
    third_bias: Row,
    output: Row,
    /// The bias of the second layer, and after that the one of the output.
    bias: Row,
}

/// What happens to one position on the way through a [`Head`].
struct Pass<V> {
    /// The second layer before and after the activation.
    sums: [f32; SECOND],
    second: [f32; 2 * SECOND],
    /// Before the activation.
    third: [V; LANES],
    output: f32,
}

impl Head {
    const ZERO: Head =
        Head { third: [ZERO; 2 * SECOND], third_bias: ZERO, output: ZERO, bias: ZERO };

    fn random(random: &mut impl FnMut(f32) -> Row) -> Head {
        let mut head = Head::ZERO;
        head.third.fill_with(|| random(0.4));
        head.output = random(0.4);
        head
    }

    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.third.iter().chain([&self.third_bias, &self.output, &self.bias])
    }

    fn rows_mut(&mut self) -> impl Iterator<Item = &mut Row> {
        self.third.iter_mut().chain([&mut self.third_bias, &mut self.output, &mut self.bias])
    }

    #[inline(always)]
    fn forward<V: Vector>(&self, sums: &[f32; SECOND]) -> Pass<V> {
        let sums: [f32; SECOND] = std::array::from_fn(|i| sums[i] + self.bias.0[i]);
        let mut second = [0.0; 2 * SECOND];
        for (i, x) in sums.iter().enumerate() {
            second[i] = x.clamp(0.0, 1.0);
            second[SECOND + i] = (x * x).min(1.0);
        }
        let mut third = self.third_bias.load::<V>();
        for (x, weights) in second.iter().zip(&self.third) {
            let (x, weights) = (V::all(*x), weights.load::<V>());
            for i in 0..LANES {
                third[i] = third[i].plus(x.times(weights[i]));
            }
        }
        let weights = self.output.load::<V>();
        let mut sum = V::all(0.0);
        for i in 0..LANES {
            let v = third[i].clamp(0.0, 1.0);
            sum = sum.plus(v.times(v).times(weights[i]));
        }
        // The first neuron is also added directly.
        let output = self.bias.0[SECOND] + sums[0] + sum.sum();
        Pass { sums, second, third, output }
    }

    /// Adds the gradients of one position. `slope` is how the loss changes with the
    /// output. Returns how it changes with the sums of the second layer.
    #[inline(always)]
    fn accumulate<V: Vector>(&mut self, head: &Head, pass: &Pass<V>, slope: f32) -> [f32; SECOND] {
        let weights = head.output.load::<V>();
        let mut gradient = self.output.load::<V>();
        let mut back = [V::all(slope); LANES];
        let mut bias = self.third_bias.load::<V>();
        for i in 0..LANES {
            let v = pass.third[i].clamp(0.0, 1.0);
            let slope = back[i].times(v);
            gradient[i] = gradient[i].plus(slope.times(v));
            // The derivative of the squared activation, which is zero outside of 0..1.
            back[i] = slope.plus(slope).times(weights[i]).where_inside(pass.third[i]);
            bias[i] = bias[i].plus(back[i]);
        }
        self.output.store(gradient);
        self.third_bias.store(bias);

        let mut slopes = [0.0; 2 * SECOND];
        for (n, slope) in slopes.iter_mut().enumerate() {
            let weights = head.third[n].load::<V>();
            let mut gradient = self.third[n].load::<V>();
            let x = V::all(pass.second[n]);
            let mut sum = V::all(0.0);
            for i in 0..LANES {
                gradient[i] = gradient[i].plus(x.times(back[i]));
                sum = sum.plus(weights[i].times(back[i]));
            }
            self.third[n].store(gradient);
            *slope = sum.sum();
        }
        let mut result = [0.0; SECOND];
        for (i, result) in result.iter_mut().enumerate() {
            let x = pass.sums[i];
            *result = if x > 0.0 && x < 1.0 { slopes[i] } else { 0.0 }
                + if x.abs() < 1.0 { 2.0 * x * slopes[SECOND + i] } else { 0.0 }
                + if i == 0 { slope } else { 0.0 };
            self.bias.0[i] += *result;
        }
        self.bias.0[SECOND] += slope;
        result
    }
}

/// One number for every weight that belongs to a block of neurons: the weight
/// itself, its gradient, or what the Adam rule remembers about it.
struct Weights {
    inputs: Vec<Row>,
    bias: Row,
    /// By output bucket and neuron of the second layer: the weights for the products of
    /// the side to move, then for the ones of the opponent.
    second: [[Row; SECOND]; OUTPUT_BUCKETS],
}

impl Weights {
    fn zero() -> Weights {
        Weights { inputs: vec![ZERO; INPUTS], bias: ZERO, second: [[ZERO; SECOND]; OUTPUT_BUCKETS] }
    }

    /// First layer of both views.
    #[inline(always)]
    fn first_layer<V: Vector>(&self, active: &Active, count: usize) -> [[V; LANES]; 2] {
        let mut values = [self.bias.load::<V>(); 2];
        let [mine, theirs] = active;
        for (&mine, &theirs) in mine[..count].iter().zip(&theirs[..count]) {
            for (values, input) in values.iter_mut().zip([mine, theirs]) {
                let row = self.inputs[usize::from(input)].load::<V>();
                for i in 0..LANES {
                    values[i] = values[i].plus(row[i]);
                }
            }
        }
        values
    }

    /// The neurons of both views, multiplied in pairs.
    #[inline(always)]
    fn products<V: Vector>(values: &[[V; LANES]; 2]) -> [V; LANES] {
        std::array::from_fn(|i| {
            let view = &values[i / HALF];
            view[i % HALF].clamp(0.0, 1.0).times(view[HALF + i % HALF].clamp(0.0, 1.0))
        })
    }

    /// What these neurons contribute to the second layer for each position.
    #[inline(always)]
    fn contribute<V: Vector>(&self, portion: &Portion, outputs: &mut [[f32; SECOND]]) {
        for (p, (active, outputs)) in portion.active.iter().zip(outputs).enumerate() {
            let values = self.first_layer::<V>(active, usize::from(portion.counts[p]));
            let products = Self::products(&values);
            for (output, weights) in outputs.iter_mut().zip(&self.second[portion.bucket(p)]) {
                let weights = weights.load::<V>();
                let mut sum = V::all(0.0);
                for i in 0..LANES {
                    sum = sum.plus(products[i].times(weights[i]));
                }
                *output = sum.sum();
            }
        }
    }

    /// Adds up the gradients of all positions.
    #[inline(always)]
    fn accumulate<V: Vector>(&mut self, network: &Weights, portion: &Portion) {
        for (p, active) in portion.active.iter().enumerate() {
            let count = usize::from(portion.counts[p]);
            let bucket = portion.bucket(p);
            let values = network.first_layer::<V>(active, count);
            let products = Self::products(&values);
            // How the loss changes with each product.
            let mut slopes = [V::all(0.0); LANES];
            for (neuron, slope) in portion.slopes[p].iter().enumerate() {
                let slope = V::all(*slope);
                let weights = network.second[bucket][neuron].load::<V>();
                let gradient = &mut self.second[bucket][neuron];
                let mut sums = gradient.load::<V>();
                for i in 0..LANES {
                    slopes[i] = slopes[i].plus(slope.times(weights[i]));
                    sums[i] = sums[i].plus(slope.times(products[i]));
                }
                gradient.store(sums);
            }
            let mut bias = self.bias.load::<V>();
            for (view, (values, active)) in values.iter().zip(active).enumerate() {
                // If one factor changes, the product changes by the other one.
                let back: [V; LANES] = std::array::from_fn(|i| {
                    let other = values[(i + HALF) % LANES].clamp(0.0, 1.0);
                    slopes[view * HALF + i % HALF].times(other).where_inside(values[i])
                });
                for i in 0..LANES {
                    bias[i] = bias[i].plus(back[i]);
                }
                for &input in &active[..count] {
                    let row = &mut self.inputs[usize::from(input)];
                    let mut sums = row.load::<V>();
                    for i in 0..LANES {
                        sums[i] = sums[i].plus(back[i]);
                    }
                    row.store(sums);
                }
            }
            self.bias.store(bias);
        }
    }
}

/// How much to change the weights after a batch.
struct Step {
    rate: f32,
    decay: f32,
    inverse_batch: f32,
    correct_first: f32,
    correct_second: f32,
}

impl Step {
    const FIRST: f32 = 0.9;
    const SECOND: f32 = 0.999;

    /// `number` counts the steps, beginning with 1.
    fn new(number: u64, rate: f32, decay: f32, batch: usize) -> Step {
        let correction = |b: f32| (1.0 / (1.0 - f64::from(b).powf(number as f64))) as f32;
        Step {
            rate,
            decay: 1.0 - rate * decay,
            inverse_batch: 1.0 / batch as f32,
            correct_first: correction(Self::FIRST),
            correct_second: correction(Self::SECOND),
        }
    }

    /// The Adam rule. Resets the gradient.
    #[inline(always)]
    fn apply<V: Vector>(
        &self,
        weights: &mut [f32; 8],
        gradient: &mut [f32; 8],
        first: &mut [f32; 8],
        second: &mut [f32; 8],
    ) {
        let blend = |old: &[f32; 8], share: f32, new: V| {
            V::load(old).times(V::all(share)).plus(new.times(V::all(1.0 - share)))
        };
        let g = V::load(gradient).times(V::all(self.inverse_batch));
        let mean = blend(first, Self::FIRST, g);
        let square = blend(second, Self::SECOND, g.times(g));
        let deviation = square.times(V::all(self.correct_second)).root().plus(V::all(1e-8));
        let change = mean.times(V::all(self.rate * self.correct_first)).over(deviation);
        let changed = V::load(weights).times(V::all(self.decay)).minus(change);
        changed.clamp(-WEIGHT_LIMIT, WEIGHT_LIMIT).store(weights);
        mean.store(first);
        square.store(second);
        V::all(0.0).store(gradient);
    }

    #[inline(always)]
    fn apply_row<V: Vector>(
        &self,
        weights: &mut Row,
        gradient: &mut Row,
        first: &mut Row,
        second: &mut Row,
    ) {
        let weights = weights.0.as_chunks_mut::<8>().0;
        let gradient = gradient.0.as_chunks_mut::<8>().0;
        let (first, second) = (first.0.as_chunks_mut::<8>().0, second.0.as_chunks_mut::<8>().0);
        for i in 0..LANES {
            self.apply::<V>(&mut weights[i], &mut gradient[i], &mut first[i], &mut second[i]);
        }
    }
}

/// Everything about one block of neurons.
struct Block {
    /// What is learned, with the two moments of the Adam rule.
    own: [Weights; 3],
    /// The same for the input weights shared by all king buckets.
    shared: [Vec<Row>; 3],
    /// The part of the resulting network. Its input weights include the shared
    /// ones.
    network: Weights,
    /// With respect to the network.
    gradient: Weights,
    /// Contribution to the second layer for every position of the batch.
    outputs: Vec<[f32; SECOND]>,
}

impl Block {
    fn new(batch: usize, rng: &mut Rng) -> Block {
        let mut random = |range: f32| Row(std::array::from_fn(|_| (rng.unit() - 0.5) * range));
        let mut own = [Weights::zero(), Weights::zero(), Weights::zero()];
        let mut shared = [vec![ZERO; SHARED], vec![ZERO; SHARED], vec![ZERO; SHARED]];
        // About a dozen inputs are active at a time, half of the activations
        // should start inside the useful range. The buckets do not differ yet.
        shared[0].fill_with(|| random(0.2));
        own[0].bias = Row([0.2; BLOCK]);
        for row in own[0].second.as_flattened_mut() {
            *row = random(0.4);
        }
        let mut block = Block {
            own,
            shared,
            network: Weights::zero(),
            gradient: Weights::zero(),
            outputs: vec![[0.0; SECOND]; batch],
        };
        block.assemble();
        block
    }

    /// Makes the network from what has been learned.
    fn assemble(&mut self) {
        for (i, (sum, own)) in self.network.inputs.iter_mut().zip(&self.own[0].inputs).enumerate() {
            let shared = &self.shared[0][i % SHARED];
            *sum = Row(std::array::from_fn(|n| own.0[n] + shared.0[n]));
        }
        self.network.bias = self.own[0].bias;
        self.network.second = self.own[0].second;
    }

    /// Changes the weights according to the gradients.
    #[inline(always)]
    fn learn<V: Vector>(&mut self, step: &Step) {
        let [own, first, second] = &mut self.own;
        let [shared, shared_first, shared_second] = &mut self.shared;
        let gradient = &mut self.gradient;
        for input in 0..SHARED {
            // The shared weights influence all buckets, so their gradient is
            // the sum over the buckets.
            let mut sum = [V::all(0.0); LANES];
            for at in (input..INPUTS).step_by(SHARED) {
                let row = &mut gradient.inputs[at];
                for (sum, part) in sum.iter_mut().zip(row.load::<V>()) {
                    *sum = sum.plus(part);
                }
                let (first, second) = (&mut first.inputs[at], &mut second.inputs[at]);
                step.apply_row::<V>(&mut own.inputs[at], row, first, second);
            }
            let mut row = ZERO;
            row.store(sum);
            let shared = &mut shared[input];
            let (first, second) = (&mut shared_first[input], &mut shared_second[input]);
            step.apply_row::<V>(shared, &mut row, first, second);
            let shared = shared.load::<V>();
            for at in (input..INPUTS).step_by(SHARED) {
                let own = own.inputs[at].load::<V>();
                let sums = std::array::from_fn(|i| own[i].plus(shared[i]));
                self.network.inputs[at].store::<V>(sums);
            }
        }
        step.apply_row::<V>(&mut own.bias, &mut gradient.bias, &mut first.bias, &mut second.bias);
        let rows = own.second.as_flattened_mut().iter_mut();
        let rows = rows.zip(gradient.second.as_flattened_mut());
        let rows = rows.zip(first.second.as_flattened_mut());
        for (((own, gradient), first), second) in rows.zip(second.second.as_flattened_mut()) {
            step.apply_row::<V>(own, gradient, first, second);
        }
        self.network.bias = own.bias;
        self.network.second = own.second;
    }
}

// The same for processors with AVX2, which is found out at run time.
#[cfg(target_arch = "x86_64")]
mod fast {
    use super::{Block, Head, Portion, SECOND, Step, Vector, Weights};
    use std::arch::x86_64::*;

    // SAFETY (for all of them): vectors of this kind are only used in the
    // functions below, which require AVX2.
    impl Vector for __m256 {
        #[inline(always)]
        fn load(from: &[f32; 8]) -> Self {
            unsafe { _mm256_loadu_ps(from.as_ptr()) }
        }
        #[inline(always)]
        fn store(self, to: &mut [f32; 8]) {
            unsafe { _mm256_storeu_ps(to.as_mut_ptr(), self) }
        }
        #[inline(always)]
        fn all(x: f32) -> Self {
            unsafe { _mm256_set1_ps(x) }
        }
        #[inline(always)]
        fn plus(self, other: Self) -> Self {
            unsafe { _mm256_add_ps(self, other) }
        }
        #[inline(always)]
        fn minus(self, other: Self) -> Self {
            unsafe { _mm256_sub_ps(self, other) }
        }
        #[inline(always)]
        fn times(self, other: Self) -> Self {
            unsafe { _mm256_mul_ps(self, other) }
        }
        #[inline(always)]
        fn over(self, other: Self) -> Self {
            unsafe { _mm256_div_ps(self, other) }
        }
        #[inline(always)]
        fn root(self) -> Self {
            unsafe { _mm256_sqrt_ps(self) }
        }
        #[inline(always)]
        fn clamp(self, low: f32, high: f32) -> Self {
            unsafe { _mm256_min_ps(_mm256_max_ps(self, Self::all(low)), Self::all(high)) }
        }
        #[inline(always)]
        fn where_inside(self, x: Self) -> Self {
            unsafe {
                let above = _mm256_cmp_ps::<_CMP_GT_OQ>(x, _mm256_setzero_ps());
                let below = _mm256_cmp_ps::<_CMP_LT_OQ>(x, _mm256_set1_ps(1.0));
                _mm256_and_ps(self, _mm256_and_ps(above, below))
            }
        }
    }

    #[target_feature(enable = "avx2")]
    pub fn contribute(network: &Weights, portion: &Portion, outputs: &mut [[f32; SECOND]]) {
        network.contribute::<__m256>(portion, outputs);
    }

    #[target_feature(enable = "avx2")]
    pub fn compare(portion: &mut Portion, heads: &[Head], learn: bool) {
        portion.compare::<__m256>(heads, learn);
    }

    #[target_feature(enable = "avx2")]
    pub fn accumulate(gradient: &mut Weights, network: &Weights, portion: &Portion) {
        gradient.accumulate::<__m256>(network, portion);
    }

    #[target_feature(enable = "avx2")]
    pub fn learn(block: &mut Block, step: &Step) {
        block.learn::<__m256>(step);
    }
}

macro_rules! dispatch {
    ($fast:expr, $slow:expr) => {{
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx2") {
            // SAFETY: the processor has AVX2.
            unsafe { $fast }
        } else {
            $slow
        }
        #[cfg(not(target_arch = "x86_64"))]
        $slow
    }};
}

fn contribute(network: &Weights, portion: &Portion, outputs: &mut [[f32; SECOND]]) {
    dispatch!(
        fast::contribute(network, portion, outputs),
        network.contribute::<[f32; 8]>(portion, outputs)
    );
}

fn compare(portion: &mut Portion, heads: &[Head], learn: bool) {
    dispatch!(fast::compare(portion, heads, learn), portion.compare::<[f32; 8]>(heads, learn));
}

fn accumulate(gradient: &mut Weights, network: &Weights, portion: &Portion) {
    dispatch!(
        fast::accumulate(gradient, network, portion),
        gradient.accumulate::<[f32; 8]>(network, portion)
    );
}

fn learn(block: &mut Block, step: &Step) {
    dispatch!(fast::learn(block, step), block.learn::<[f32; 8]>(step));
}

/// Everything after the first two layers, by output bucket, with the two moments of the
/// Adam rule.
struct Heads {
    own: Vec<Head>,
    first: Vec<Head>,
    second: Vec<Head>,
}

/// Lets several threads work through numbered tasks together.
struct Crew {
    barrier: Barrier,
    /// The next task of every phase.
    next: [AtomicUsize; 4],
}

impl Crew {
    /// Has to be called by all threads, with the phases in turn. Every task is
    /// done by one of them. Returns when all tasks are done.
    fn work(&self, phase: usize, tasks: usize, mut work: impl FnMut(usize)) {
        loop {
            let task = self.next[phase].fetch_add(1, Relaxed);
            if task >= tasks {
                break;
            }
            work(task);
        }
        if self.barrier.wait().is_leader() {
            // Nobody comes back to this phase before this thread, too, has gone
            // through all the others.
            self.next[phase].store(0, Relaxed);
        }
    }
}

// If a thread panics, the whole program ends, so locks are never poisoned.
fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().expect("no thread has panicked")
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().expect("no thread has panicked")
}

/// How the weights are stored in the file of the network.
#[derive(Clone, Copy)]
enum Format {
    Input,
    Second,
    SecondBias,
    Float,
}

impl Format {
    /// How many bytes, and what stands for 1.
    fn size_and_unit(self) -> (usize, f32) {
        match self {
            Format::Input => (2, FEATURE_UNIT as f32),
            Format::Second => (1, SECOND_UNIT as f32),
            Format::SecondBias => (4, (PRODUCT_UNIT * SECOND_UNIT) as f32),
            Format::Float => (4, 1.0),
        }
    }

    fn write(self, weight: f32, to: &mut Vec<u8>) {
        let (size, unit) = self.size_and_unit();
        let number = match self {
            Format::Float => weight.to_le_bytes(),
            Format::SecondBias => ((weight * unit).round() as i32).to_le_bytes(),
            _ => {
                let limited = weight.clamp(-WEIGHT_LIMIT, WEIGHT_LIMIT);
                ((limited * unit).round() as i32).to_le_bytes()
            }
        };
        to.extend_from_slice(&number[..size]);
    }

    fn read(self, from: &mut &[u8]) -> f32 {
        let (size, unit) = self.size_and_unit();
        let bytes = from.split_off(..size).expect("the size of the file has been checked");
        match (self, bytes) {
            (Format::Float, &[a, b, c, d]) => f32::from_le_bytes([a, b, c, d]),
            (_, &[a, b, c, d]) => i32::from_le_bytes([a, b, c, d]) as f32 / unit,
            (_, &[a, b]) => f32::from(i16::from_le_bytes([a, b])) / unit,
            (_, bytes) => f32::from(bytes[0] as i8) / unit,
        }
    }
}

struct Trainer {
    blocks: Vec<RwLock<Block>>,
    heads: RwLock<Heads>,
    steps: u64,
    threads: usize,
    batch: usize,
}

impl Trainer {
    fn new(threads: usize, batch: usize, seed: u64) -> Trainer {
        let mut rng = Rng::new(seed);
        let blocks = (0..BLOCKS).map(|_| RwLock::new(Block::new(batch, &mut rng))).collect();
        let mut random = |range: f32| Row(std::array::from_fn(|_| (rng.unit() - 0.5) * range));
        let own = (0..OUTPUT_BUCKETS).map(|_| Head::random(&mut random)).collect();
        let zero = vec![Head::ZERO; OUTPUT_BUCKETS];
        Trainer {
            blocks,
            heads: RwLock::new(Heads { own, first: zero.clone(), second: zero }),
            steps: 0,
            threads,
            batch,
        }
    }

    /// Trains on the records in order and returns the mean loss.
    fn run(&mut self, records: &[Record], target: Target, rate: f32, decay: f32) -> f64 {
        let batches = records.len() / self.batch;
        let (blocks, heads, batch, first_step) =
            (&self.blocks, &self.heads, self.batch, self.steps);
        let portions: Vec<RwLock<Portion>> =
            (0..batch.div_ceil(PORTION)).map(|_| RwLock::default()).collect();
        let crew = Crew { barrier: Barrier::new(self.threads), next: Default::default() };
        let loss = RwLock::new(0.0);

        let work = || {
            for b in 0..batches {
                let records = &records[b * batch..(b + 1) * batch];
                crew.work(0, portions.len(), |p| {
                    let records = records.chunks(PORTION).nth(p).expect("one for each portion");
                    write(&portions[p]).prepare(records, target);
                });
                crew.work(1, BLOCKS, |n| {
                    let block = &mut *write(&blocks[n]);
                    for (portion, outputs) in portions.iter().zip(block.outputs.chunks_mut(PORTION))
                    {
                        contribute(&block.network, &read(portion), outputs);
                    }
                });
                crew.work(2, portions.len(), |p| {
                    let portion = &mut *write(&portions[p]);
                    for block in blocks {
                        portion.add(&read(block).outputs[p * PORTION..]);
                    }
                    portion.heads.resize(OUTPUT_BUCKETS, Head::ZERO);
                    compare(portion, &read(heads).own, true);
                });
                let step = Step::new(first_step + b as u64 + 1, rate, decay, batch);
                crew.work(3, BLOCKS + 1, |n| {
                    if let Some(block) = blocks.get(n) {
                        let block = &mut *write(block);
                        for portion in &portions {
                            accumulate(&mut block.gradient, &block.network, &read(portion));
                        }
                        learn(block, &step);
                    } else {
                        let Heads { own, first, second } = &mut *write(heads);
                        let mut gradient = vec![Head::ZERO; OUTPUT_BUCKETS];
                        for portion in &portions {
                            let portion = &mut *write(portion);
                            *write(&loss) += portion.loss;
                            for (sum, part) in gradient.iter_mut().zip(portion.heads.drain(..)) {
                                for (sum, part) in sum.rows_mut().zip(part.rows()) {
                                    sum.0
                                        .iter_mut()
                                        .zip(part.0)
                                        .for_each(|(sum, part)| *sum += part);
                                }
                            }
                        }
                        let moments = first.iter_mut().zip(second);
                        for ((own, gradient), (first, second)) in
                            own.iter_mut().zip(&mut gradient).zip(moments)
                        {
                            let rows = own.rows_mut().zip(gradient.rows_mut());
                            let moments = first.rows_mut().zip(second.rows_mut());
                            for ((own, gradient), (first, second)) in rows.zip(moments) {
                                step.apply_row::<[f32; 8]>(own, gradient, first, second);
                            }
                        }
                    }
                });
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..self.threads {
                scope.spawn(work);
            }
        });
        self.steps += batches as u64;
        *read(&loss) / (batches * batch).max(1) as f64
    }

    /// Mean loss on records that are not trained on.
    fn validate(&self, records: &[Record], target: Target) -> f64 {
        let next = AtomicUsize::new(0);
        let total = RwLock::new(0.0);
        std::thread::scope(|scope| {
            for _ in 0..self.threads {
                scope.spawn(|| {
                    let heads = read(&self.heads);
                    let mut portion = Portion::default();
                    let mut part = Vec::new();
                    while let Some(records) =
                        records.chunks(PORTION).nth(next.fetch_add(1, Relaxed))
                    {
                        portion.prepare(records, target);
                        part.resize(records.len(), [0.0; SECOND]);
                        for block in &self.blocks {
                            contribute(&read(block).network, &portion, &mut part);
                            portion.add(&part);
                        }
                        compare(&mut portion, &heads.own, false);
                        *write(&total) += portion.loss;
                    }
                });
            }
        });
        *read(&total) / records.len().max(1) as f64
    }

    /// Goes through all weights of the network in the order of its file.
    #[expect(clippy::needless_range_loop, reason = "the neuron comes last in the file")]
    fn for_each_weight(&self, mut visit: impl FnMut(&mut f32, Format)) {
        let mut blocks: Vec<_> = self.blocks.iter().map(write).collect();
        let heads = &mut write(&self.heads).own;
        // In the engine, the neurons that are multiplied with each other are half of
        // the first layer apart.
        let mut visit_neurons = |row: &dyn Fn(&mut Weights) -> &mut Row| {
            for half in 0..2 {
                for block in &mut blocks {
                    let (_, numbers) = row(&mut block.network).0.split_at_mut(half * BLOCK / 2);
                    numbers[..BLOCK / 2].iter_mut().for_each(|x| visit(x, Format::Input));
                }
            }
        };
        for input in 0..INPUTS {
            visit_neurons(&|w| &mut w.inputs[input]);
        }
        visit_neurons(&|w| &mut w.bias);
        for (bucket, head) in heads.iter_mut().enumerate() {
            for first in (0..2 * PRODUCTS).step_by(4) {
                for neuron in 0..SECOND {
                    for product in first..first + 4 {
                        let (view, at) = (product / PRODUCTS, product % PRODUCTS);
                        let (block, at) = (at / (BLOCK / 2), at % (BLOCK / 2));
                        let row = &mut blocks[block].network.second[bucket][neuron];
                        visit(&mut row.0[view * BLOCK / 2 + at], Format::Second);
                    }
                }
            }
            let (second_bias, output_bias) = head.bias.0.split_at_mut(SECOND);
            second_bias.iter_mut().for_each(|x| visit(x, Format::SecondBias));
            let rows = head.third.iter_mut().chain([&mut head.third_bias, &mut head.output]);
            rows.flat_map(|row| &mut row.0).for_each(|x| visit(x, Format::Float));
            visit(&mut output_bias[0], Format::Float);
            // The engine's structure ends at a multiple of 64 bytes.
            let used = 4 * (SECOND * PRODUCTS / 2 + SECOND + (2 * SECOND + 2) * THIRD + 1);
            for _ in 0..(size_of::<EngineHead>() - used) / 4 {
                visit(&mut 0.0, Format::Float);
            }
        }
    }

    /// The network in the format the engine loads.
    fn quantized(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(NETWORK_BYTES);
        self.for_each_weight(|weight, format| format.write(*weight, &mut bytes));
        assert_eq!(bytes.len(), NETWORK_BYTES, "the layout differs from the engine's");
        bytes
    }

    /// Reads a finished network, for validating only.
    fn load_network(&mut self, path: &Path) -> std::io::Result<()> {
        let bytes = std::fs::read(path)?;
        if bytes.len() != NETWORK_BYTES {
            return Err(std::io::Error::other("made for a different network layout"));
        }
        let mut rest = &*bytes;
        self.for_each_weight(|weight, format| *weight = format.read(&mut rest));
        Ok(())
    }

    /// What has been learned, for continuing later.
    fn learned(&self) -> Vec<f32> {
        let mut all = Vec::new();
        for block in &self.blocks {
            let block = read(block);
            let own = &block.own[0];
            let second = own.second.as_flattened();
            let rows = own.inputs.iter().chain(&block.shared[0]).chain([&own.bias]).chain(second);
            all.extend(rows.flat_map(|row| row.0));
        }
        all.extend(read(&self.heads).own.iter().flat_map(|head| head.rows().flat_map(|row| row.0)));
        all
    }

    fn save_state(&self, path: &Path) -> std::io::Result<()> {
        let bytes: Vec<u8> = self.learned().iter().flat_map(|x| x.to_le_bytes()).collect();
        std::fs::write(path, bytes)
    }

    /// Continues with saved weights, but a new schedule.
    fn load_state(&mut self, path: &Path) -> std::io::Result<()> {
        let bytes = std::fs::read(path)?;
        if bytes.len() != self.learned().len() * 4 {
            return Err(std::io::Error::other("made for a different network layout"));
        }
        let mut numbers = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
        for block in &self.blocks {
            let block = &mut *write(block);
            let own = &mut block.own[0];
            let second = own.second.as_flattened_mut();
            let rows = own.inputs.iter_mut().chain(&mut block.shared[0]);
            for row in rows.chain([&mut own.bias]).chain(second) {
                for (x, n) in row.0.iter_mut().zip(&mut numbers) {
                    *x = n;
                }
            }
            block.assemble();
        }
        let heads = &mut write(&self.heads).own;
        let rows = heads.iter_mut().flat_map(Head::rows_mut);
        for (x, n) in rows.flat_map(|row| &mut row.0).zip(&mut numbers) {
            *x = n;
        }
        Ok(())
    }
}

/// `validate --net NET --data FILE [--limit N]`
///
/// How far a network is off on average. Networks can only be compared on games
/// that none of them was trained with.
pub fn validate_command(mut args: Args) {
    let net = PathBuf::from(args.text("--net").unwrap_or_else(|| fail("--net: file missing")));
    let data = PathBuf::from(args.text("--data").unwrap_or_else(|| fail("--data: file missing")));
    let limit: usize = args.get("--limit", 2_000_000);
    let threads: usize = args.get("--threads", 6);
    let scale: f32 = args.get("--scale", ferrum_engine::nnue::SCALE as f32);
    args.done();
    let mut trainer = Trainer::new(threads, 1, 1);
    trainer.load_network(&net).unwrap_or_else(|e| fail(format!("cannot read the network: {e}")));
    let unreadable = |e: std::io::Error| -> ! { fail(format!("cannot read the data: {e}")) };
    let blocks = data::open(&data).unwrap_or_else(|e| unreadable(e));
    let mut records = Vec::new();
    for block in blocks.iter().take(limit.div_ceil(DataBlock::SIZE)) {
        block.unpack(&mut records).unwrap_or_else(|e| unreadable(e));
    }
    records.truncate(limit);
    let loss =
        |result_share| trainer.validate(&records, Target { result_share, scale, power: 2.0 });
    println!(
        "{} positions: {:.6} for the scores, {:.6} for the results",
        records.len(),
        loss(0.0),
        loss(1.0)
    );
}

/// `train --data FILE[,FILE...] --out NET [--millions N] ...`
///
/// `--millions` is the total amount of training. The files are gone through as
/// often as that takes, in a different order each time. The end of the last file
/// is only used for measuring the error.
pub fn command(mut args: Args) {
    let data = args.text("--data").unwrap_or_else(|| fail("--data: file missing"));
    let files: Vec<PathBuf> = data.split(',').map(|f| PathBuf::from(f.trim())).collect();
    let out = PathBuf::from(args.text("--out").unwrap_or_else(|| "ferrum.nnue".into()));
    let millions: f64 = args.get("--millions", 100.0);
    let threads: usize = args.get("--threads", 6);
    let batch: usize = args.get("--batch", 16_384);
    let rate: f32 = args.get("--rate", 0.001);
    let final_rate: f32 = args.get("--final-rate", 0.000_01);
    let decay: f32 = args.get("--decay", 0.01);
    let result_share: f32 = args.get("--result-share", 0.08);
    let final_share: f32 = args.get("--final-result-share", result_share);
    let scale: f32 = args.get("--scale", ferrum_engine::nnue::SCALE as f32);
    let power: f32 = args.get("--power", 2.5);
    let seed: u64 = args.get("--seed", 1);
    let resume = args.text("--resume").map(PathBuf::from);
    args.done();

    let unreadable = |e: std::io::Error| -> ! { fail(format!("cannot read the data: {e}")) };
    let start = Instant::now();
    let mut blocks: Vec<Vec<StoredBlock>> =
        files.iter().map(|f| data::open(f).unwrap_or_else(|e| unreadable(e))).collect();
    // The network never gets to see the last games of the last file.
    let last = blocks.last_mut().unwrap_or_else(|| fail("--data: file missing"));
    let held_out = (last.len() / 10).min(HELD_OUT.div_ceil(DataBlock::SIZE));
    let mut validation = Vec::new();
    for block in last.split_off(last.len() - held_out) {
        block.unpack(&mut validation).unwrap_or_else(|e| unreadable(e));
    }
    let blocks = blocks.into_iter().flatten().collect();
    let mut mixer =
        Mixer::new(blocks, 1 << 22, Rng::new(seed ^ 0xF00D)).unwrap_or_else(|e| unreadable(e));
    println!(
        "{} positions, {} more for validation, loaded in {:.0}s; {NET} weights",
        mixer.len(),
        validation.len(),
        start.elapsed().as_secs_f64()
    );

    let mut trainer = Trainer::new(threads, batch, seed);
    if let Some(path) = resume {
        trainer.load_state(&path).unwrap_or_else(|e| fail(format!("cannot resume: {e}")));
    }
    let chunk = batch * 64;
    let chunks = ((millions * 1e6 / chunk as f64).ceil() as usize).max(1);
    let start = Instant::now();

    // Reading and mixing happens on its own thread, one chunk ahead.
    let (send, receive) = std::sync::mpsc::sync_channel::<Vec<Record>>(1);
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let stop = &stop;
        scope.spawn(move || {
            for _ in 0..chunks {
                let records = mixer.take(chunk).unwrap_or_else(|e| unreadable(e));
                if stop.load(Relaxed) || send.send(records).is_err() {
                    return;
                }
            }
        });

        let mut recent = 0.0;
        for n in 0..chunks {
            let records = receive.recv().expect("the reader sends every chunk");
            let progress = n as f32 / chunks as f32;
            // A short warm-up, then a cosine from the first to the last rate.
            let warm = ((n + 1) as f32 / 4.0).min(1.0);
            let cosine = 0.5 * (1.0 + (std::f32::consts::PI * progress).cos());
            let now = (final_rate + (rate - final_rate) * cosine) * warm;
            let target = Target {
                result_share: result_share + (final_share - result_share) * progress,
                scale,
                power,
            };
            let loss = trainer.run(&records, target, now, decay);
            recent = if n == 0 { loss } else { 0.9 * recent + 0.1 * loss };
            if (n + 1) % (chunks / 25).max(1) == 0 || n + 1 == chunks {
                let speed = ((n + 1) * chunk) as f64 / start.elapsed().as_secs_f64();
                println!(
                    "{:5.0}M  rate {now:.6}  loss {recent:.6}  validation {:.6}  {:.0}k/s  {:.0}s",
                    ((n + 1) * chunk) as f64 / 1e6,
                    trainer.validate(&validation, target),
                    speed / 1000.0,
                    start.elapsed().as_secs_f64(),
                );
                std::fs::write(&out, trainer.quantized()).unwrap_or_else(|e| fail(e));
                trainer.save_state(&out.with_extension("state")).unwrap_or_else(|e| fail(e));
            }
        }
        stop.store(true, Relaxed);
    });
    println!("wrote {}", out.display());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Record> {
        let mut rng = Rng::new(3);
        let mut records = Vec::new();
        while records.len() < 256 {
            let plies = 4 + rng.below(40);
            if let Some(pos) = crate::openings::random_position(&mut rng, plies) {
                let score = rng.below(800) as i32 - 400;
                let mut record = Record::new(&pos, score, 0, 0).unwrap();
                record.result = rng.below(3) as u8;
                records.push(record);
            }
        }
        records
    }

    /// The gradient has to agree with the change of the loss when a weight is
    /// nudged a little.
    #[test]
    fn gradients_match_numerical_differentiation() {
        let records = sample();
        let trainer = Trainer::new(1, 256, 9);
        let target = Target { result_share: 0.3, scale: 200.0, power: 2.5 };
        let mut portion = Portion { heads: vec![Head::ZERO; OUTPUT_BUCKETS], ..Portion::default() };
        let loss = |portion: &mut Portion, learn: bool| {
            portion.prepare(&records, target);
            let mut part = vec![[0.0; SECOND]; records.len()];
            for block in &trainer.blocks {
                contribute(&read(block).network, portion, &mut part);
                portion.add(&part);
            }
            compare(portion, &read(&trainer.heads).own, learn);
            portion.loss
        };
        loss(&mut portion, true);
        for block in &trainer.blocks {
            let block = &mut *write(block);
            accumulate(&mut block.gradient, &block.network, &portion);
        }

        type Place = fn(&mut Weights, usize) -> &mut Row;
        let places: [(Place, usize); 3] = [
            (|w, i| &mut w.inputs[i], INPUTS),
            (|w, i| &mut w.second.as_flattened_mut()[i], SECOND * OUTPUT_BUCKETS),
            (|w, _| &mut w.bias, 1),
        ];
        let mut rng = Rng::new(1);
        let mut checked = [0; 3];
        let mut check = |numerical: f32, gradient: f32, kind: usize| {
            let error = (numerical - gradient).abs();
            assert!(error < 0.02 + 0.05 * numerical.abs(), "{kind}: {numerical} {gradient}");
            checked[kind] += 1;
        };
        for n in 0..1500 {
            let (place, count) = places[n % 3];
            let (block, row, i) = (rng.below(BLOCKS), rng.below(count), rng.below(BLOCK));
            let gradient = place(&mut write(&trainer.blocks[block]).gradient, row).0[i];
            if gradient.abs() < 1e-3 {
                continue;
            }
            let mut loss_with = |change: f32| {
                place(&mut write(&trainer.blocks[block]).network, row).0[i] += change;
                let loss = loss(&mut portion, false);
                place(&mut write(&trainer.blocks[block]).network, row).0[i] -= change;
                loss
            };
            let numerical = ((loss_with(2e-3) - loss_with(-2e-3)) / 4e-3) as f32;
            check(numerical, gradient, n % 3);
        }
        assert!(checked.iter().all(|n| *n > 10), "{checked:?}");

        // The same for the small layers.
        let mut checked = 0;
        for _ in 0..2000 {
            let (bucket, i) = (rng.below(OUTPUT_BUCKETS), rng.below(BLOCK));
            let row = rng.below(Head::ZERO.rows().count());
            let gradient = portion.heads[bucket].rows().nth(row).unwrap().0[i];
            if gradient.abs() < 1e-3 {
                continue;
            }
            let mut loss_with = |change: f32| {
                let nudge = |by: f32| {
                    let heads = &mut write(&trainer.heads).own;
                    heads[bucket].rows_mut().nth(row).unwrap().0[i] += by;
                };
                nudge(change);
                let loss = loss(&mut portion, false);
                nudge(-change);
                loss
            };
            let numerical = ((loss_with(2e-3) - loss_with(-2e-3)) / 4e-3) as f32;
            let error = (numerical - gradient).abs();
            assert!(error < 0.02 + 0.05 * numerical.abs(), "{row}: {numerical} {gradient}");
            checked += 1;
        }
        assert!(checked > 50, "{checked}");
    }

    #[test]
    fn training_reduces_the_loss_and_does_not_depend_on_threads() {
        let records: Vec<Record> = sample().into_iter().cycle().take(64 * 60).collect();
        let target = Target { result_share: 0.0, scale: 200.0, power: 2.0 };
        let mut one = Trainer::new(1, 64, 9);
        let mut many = Trainer::new(3, 64, 9);
        let before = one.validate(&records, target);
        let losses = [&mut one, &mut many].map(|t| t.run(&records, target, 0.002, 0.0));
        assert_eq!(losses[0], losses[1]);
        assert!(one.learned() == many.learned());
        let after = one.validate(&records, target);
        assert!(after < before * 0.5, "{before} -> {after}");
    }

    #[test]
    fn batches_need_not_fill_whole_portions() {
        let records: Vec<Record> = sample().into_iter().cycle().take(1500 * 3).collect();
        let target = Target { result_share: 0.0, scale: 200.0, power: 2.0 };
        let mut trainer = Trainer::new(2, 1500, 9);
        let before = trainer.validate(&records, target);
        trainer.run(&records, target, 0.002, 0.0);
        assert!(trainer.validate(&records, target) < before);
    }

    #[test]
    fn the_network_is_the_sum_of_own_and_shared_weights() {
        let mut trainer = Trainer::new(3, 64, 9);
        let records: Vec<Record> = sample().into_iter().cycle().take(64 * 8).collect();
        trainer.run(&records, Target { result_share: 0.5, scale: 200.0, power: 2.0 }, 0.01, 0.0);
        let bytes = trainer.quantized();
        for block in &trainer.blocks {
            let block = &mut *write(block);
            // Buckets without any position still learn through the shared weights.
            let learned = |rows: &[Row]| rows.iter().any(|r| r.0.iter().any(|w| w.abs() > 0.0));
            assert!(learned(&block.own[0].inputs) && learned(&block.shared[0]));
            block.assemble();
        }
        assert!(trainer.quantized() == bytes);

        // Reading the files gives the same or nearly the same network again.
        let folder = std::env::temp_dir().join(format!("ferrum-train-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("net"), &bytes).unwrap();
        trainer.save_state(&folder.join("state")).unwrap();
        let target = Target { result_share: 0.5, scale: 200.0, power: 2.0 };
        let mut resumed = Trainer::new(1, 64, 5);
        resumed.load_state(&folder.join("state")).unwrap();
        assert!(resumed.quantized() == bytes);
        let mut loaded = Trainer::new(1, 64, 5);
        loaded.load_network(&folder.join("net")).unwrap();
        std::fs::remove_dir_all(folder).unwrap();
        assert!(loaded.quantized() == bytes);
        let (before, after) =
            (trainer.validate(&records, target), loaded.validate(&records, target));
        assert!((before - after).abs() < 0.01 * before, "{before} {after}");
    }
}
