use core::marker::PhantomData;

use super::{Par, ProgramShape, ProgramSourceNode, checked_source_count};

pub struct ParallelArray<Steps, const N: usize>(PhantomData<Steps>);

// Reuse the ordinary binary source shape. A larger chunk is a balanced tree
// and any remaining copies follow it in source order.
type Twice<Steps> = Par<Steps, Steps>;
type Four<Steps> = Twice<Twice<Steps>>;
type Eight<Steps> = Twice<Four<Steps>>;
type Sixteen<Steps> = Twice<Eight<Steps>>;
type ThirtyTwo<Steps> = Twice<Sixteen<Steps>>;
type SixtyFour<Steps> = Twice<ThirtyTwo<Steps>>;
type OneTwentyEight<Steps> = Twice<SixtyFour<Steps>>;
type TwoFiftySix<Steps> = Twice<OneTwentyEight<Steps>>;

type UpTo2<Steps, const N: usize> = Join<Twice<Steps>, Steps, 2, N>;
type UpTo4<Steps, const N: usize> = Join<Four<Steps>, UpTo2<Steps, N>, 4, N>;
type UpTo8<Steps, const N: usize> = Join<Eight<Steps>, UpTo4<Steps, N>, 8, N>;
type UpTo16<Steps, const N: usize> = Join<Sixteen<Steps>, UpTo8<Steps, N>, 16, N>;
type UpTo32<Steps, const N: usize> = Join<ThirtyTwo<Steps>, UpTo16<Steps, N>, 32, N>;
type UpTo64<Steps, const N: usize> = Join<SixtyFour<Steps>, UpTo32<Steps, N>, 64, N>;
type UpTo128<Steps, const N: usize> = Join<OneTwentyEight<Steps>, UpTo64<Steps, N>, 128, N>;
type UpTo256<Steps, const N: usize> = Join<TwoFiftySix<Steps>, UpTo128<Steps, N>, 256, N>;

struct Join<Chunk, Tail, const WIDTH: usize, const N: usize>(PhantomData<(Chunk, Tail)>);

enum Selection {
    Tail,
    Chunk,
    Both,
}

impl<Chunk, Tail, const WIDTH: usize, const N: usize> Join<Chunk, Tail, WIDTH, N> {
    const SELECTION: Selection = if N & WIDTH == 0 {
        Selection::Tail
    } else if N & (WIDTH - 1) == 0 {
        Selection::Chunk
    } else {
        Selection::Both
    };

    const fn count(chunk: usize, tail: usize, marker_rows: usize) -> usize {
        match Self::SELECTION {
            Selection::Tail => tail,
            Selection::Chunk => chunk,
            Selection::Both => checked_source_count(chunk, tail, marker_rows),
        }
    }
}

impl<Chunk: ProgramShape, Tail: ProgramShape, const WIDTH: usize, const N: usize> ProgramShape
    for Join<Chunk, Tail, WIDTH, N>
{
    const SOURCE_NODE: ProgramSourceNode = match Self::SELECTION {
        Selection::Tail => Tail::SOURCE_NODE,
        Selection::Chunk => Chunk::SOURCE_NODE,
        Selection::Both => ProgramSourceNode::par(&Chunk::SOURCE_NODE, &Tail::SOURCE_NODE),
    };
    const EVENT_COUNT: usize = Self::count(Chunk::EVENT_COUNT, Tail::EVENT_COUNT, 0);
    const SCOPE_MARKER_COUNT: usize =
        Self::count(Chunk::SCOPE_MARKER_COUNT, Tail::SCOPE_MARKER_COUNT, 3);
    const RESOLVER_MARKER_COUNT: usize =
        Self::count(Chunk::RESOLVER_MARKER_COUNT, Tail::RESOLVER_MARKER_COUNT, 0);
}

impl<Steps: ProgramShape, const N: usize> ProgramShape for ParallelArray<Steps, N> {
    const SOURCE_NODE: ProgramSourceNode = {
        assert!(N >= 1 && N <= u8::MAX as usize + 1, "parallel array width");
        UpTo256::<Steps, N>::SOURCE_NODE
    };
    const EVENT_COUNT: usize = UpTo256::<Steps, N>::EVENT_COUNT;
    const SCOPE_MARKER_COUNT: usize = UpTo256::<Steps, N>::SCOPE_MARKER_COUNT;
    const RESOLVER_MARKER_COUNT: usize = UpTo256::<Steps, N>::RESOLVER_MARKER_COUNT;
}
