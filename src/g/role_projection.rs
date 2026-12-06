use core::marker::PhantomData;

use super::{ProgramProjection, ProgramShape};
use crate::global::compiled::images::{
    COMPACT_DESCRIPTOR_BYTE_CAPACITY, PROGRAM_IMAGE_STORAGE_BYTE_CAPACITY,
};
use crate::global::role_program::ROLE_IMAGE_STORAGE_BYTE_CAPACITY;

#[cfg(kani)]
mod kani;
mod source_order;
#[cfg(all(test, hibana_repo_tests))]
mod tests;

struct RoleProjection<const ROLE: u8, Steps, const CAPACITY: usize>(PhantomData<Steps>);
struct ActorProjection<const ACTOR: u8, Steps, const CAPACITY: usize>(PhantomData<Steps>);
struct ProgramProjectionBlob<Steps, const CAPACITY: usize, const N: usize>(PhantomData<Steps>);
struct ActorProjectionBlob<const ACTOR: u8, Steps, const CAPACITY: usize, const N: usize>(
    PhantomData<Steps>,
);

// Stable Rust cannot use a source-dependent associated constant as a const
// generic argument. Each selected arm calls a const function, so unselected
// actors do not evaluate their image constants. The role wrapper remains typed
// by the requested logical role; only immutable construction is shared.
macro_rules! actor_cases {
    ($value:expr, |$actor:ident| $body:expr; $($number:literal),+ $(,)?) => {
        match $value {
            $($number => {
                const $actor: u8 = $number;
                $body
            }),+
        }
    };
}

macro_rules! with_actor {
    ($value:expr, |$actor:ident| $body:expr) => {
        actor_cases!($value, |$actor| $body;
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
            16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31,
            32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47,
            48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63,
            64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79,
            80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95,
            96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111,
            112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127,
            128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, 143,
            144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159,
            160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173, 174, 175,
            176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191,
            192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206, 207,
            208, 209, 210, 211, 212, 213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223,
            224, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 239,
            240, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 251, 252, 253, 254, 255,
        )
    };
}

enum ProjectionRows<const E: usize> {
    Role(&'static crate::global::role_program::RoleLocalRows<E>),
    Actor(&'static crate::global::role_program::ActorLocalRows<E>),
}

impl<Steps, const CAPACITY: usize, const N: usize> ProgramProjectionBlob<Steps, CAPACITY, N>
where
    Steps: ProgramShape,
{
    const BYTES: Option<crate::global::compiled::images::ProgramImageBytes<N>> =
        crate::global::compiled::images::ProgramImageBytes::<N>::from_source_if_fits(
            &ProgramProjection::<Steps, CAPACITY>::SOURCE,
            ProgramProjection::<Steps, CAPACITY>::PROGRAM_COLUMNS,
        );
}

impl<Steps, const CAPACITY: usize> ProgramProjection<Steps, CAPACITY>
where
    Steps: ProgramShape,
{
    const SCOPE_FACTS: &'static crate::global::role_program::ScopeFacts<CAPACITY> =
        &crate::global::role_program::ScopeFacts::new(Self::SOURCE_EFF_LIST);

    const PROGRAM_PLAN: crate::global::compiled::images::ProgramImagePlan =
        crate::global::compiled::images::ProgramImagePlan::from_source(&Self::SOURCE);
    const PROGRAM_COLUMNS: crate::global::compiled::images::ProgramImageColumns =
        Self::PROGRAM_PLAN.columns();
    const PROGRAM_BLOB_LEN: usize = Self::PROGRAM_PLAN.blob_len();
    const fn program_ref<const N: usize>() -> crate::global::compiled::images::CompiledProgramRef {
        let bytes = match &ProgramProjectionBlob::<Steps, CAPACITY, N>::BYTES {
            Some(bytes) => bytes,
            None => panic!("program bucket selection"),
        };
        let program = bytes.compiled_ref(&Self::IMAGE, Self::PROGRAM_COLUMNS);
        if !program.covers_source_counts(
            Steps::EVENT_COUNT,
            Steps::SCOPE_MARKER_COUNT,
            Steps::RESOLVER_MARKER_COUNT,
        ) {
            crate::invariant();
        }
        program
    }

    const PROGRAM_REF: crate::global::compiled::images::CompiledProgramRef = {
        // Build immutable facts before semantic validation so that ownership-
        // aware checks can consume actor projections. Only the public witness
        // boundary below certifies execution; a byte image is not that witness.
        if Self::PROGRAM_BLOB_LEN <= 32 {
            Self::program_ref::<32>()
        } else if Self::PROGRAM_BLOB_LEN <= 64 {
            Self::program_ref::<64>()
        } else if Self::PROGRAM_BLOB_LEN <= 96 {
            Self::program_ref::<96>()
        } else if Self::PROGRAM_BLOB_LEN <= 128 {
            Self::program_ref::<128>()
        } else if Self::PROGRAM_BLOB_LEN <= 192 {
            Self::program_ref::<192>()
        } else if Self::PROGRAM_BLOB_LEN <= 256 {
            Self::program_ref::<256>()
        } else if Self::PROGRAM_BLOB_LEN <= 384 {
            Self::program_ref::<384>()
        } else if Self::PROGRAM_BLOB_LEN <= 512 {
            Self::program_ref::<512>()
        } else if Self::PROGRAM_BLOB_LEN <= 1024 {
            Self::program_ref::<1024>()
        } else if Self::PROGRAM_BLOB_LEN <= 2048 {
            Self::program_ref::<2048>()
        } else if Self::PROGRAM_BLOB_LEN <= 4096 {
            Self::program_ref::<4096>()
        } else if Self::PROGRAM_BLOB_LEN <= 8192 {
            Self::program_ref::<8192>()
        } else if Self::PROGRAM_BLOB_LEN <= 16384 {
            Self::program_ref::<16384>()
        } else if Self::PROGRAM_BLOB_LEN <= 32768 {
            Self::program_ref::<32768>()
        } else if Self::PROGRAM_BLOB_LEN <= COMPACT_DESCRIPTOR_BYTE_CAPACITY {
            Self::program_ref::<{ COMPACT_DESCRIPTOR_BYTE_CAPACITY }>()
        } else if Self::PROGRAM_BLOB_LEN <= PROGRAM_IMAGE_STORAGE_BYTE_CAPACITY {
            Self::program_ref::<{ PROGRAM_IMAGE_STORAGE_BYTE_CAPACITY }>()
        } else {
            panic!("program image exceeds compact offset domain")
        }
    };
}

impl<const ROLE: u8, Steps, const CAPACITY: usize> RoleProjection<ROLE, Steps, CAPACITY>
where
    Steps: ProgramShape,
{
    const ACTOR: u8 =
        match ProgramProjection::<Steps, CAPACITY>::PROGRAM_REF.initial_actor_for(ROLE) {
            Some(actor) => actor,
            None => ROLE,
        };

    const IMAGE_REF: &'static crate::global::role_program::RoleImageRef = if Self::ACTOR == ROLE {
        actor_image_ref::<ROLE, Steps, CAPACITY>()
    } else {
        with_actor!(
            Self::ACTOR,
            |ACTOR| actor_image_ref::<ACTOR, Steps, CAPACITY>()
        )
    };
}

const fn actor_image_ref<const ACTOR: u8, Steps: ProgramShape, const CAPACITY: usize>()
-> &'static crate::global::role_program::RoleImageRef {
    &ActorProjection::<ACTOR, Steps, CAPACITY>::IMAGE_REF
}

impl<const ACTOR: u8, Steps, const CAPACITY: usize> ActorProjection<ACTOR, Steps, CAPACITY>
where
    Steps: ProgramShape,
{
    const SOURCE_ROWS: ProjectionRows<CAPACITY> = {
        if Steps::SOURCE_NODE.has_delegation() {
            ProjectionRows::Actor(&crate::global::role_program::ActorLocalRows::new(
                &ProgramProjection::<Steps, CAPACITY>::PROGRAM_REF,
                ACTOR,
            ))
        } else {
            ProjectionRows::Role(&crate::global::role_program::RoleLocalRows::new(
                ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST,
                ACTOR,
            ))
        }
    };
    const ROWS: crate::global::role_program::LocalRows<'static, CAPACITY> = match Self::SOURCE_ROWS
    {
        ProjectionRows::Actor(rows) => crate::global::role_program::LocalRows::Actor(rows),
        ProjectionRows::Role(rows) => crate::global::role_program::LocalRows::Role(rows),
    };
    const COUNTS: crate::global::compiled::lowering::RoleCompiledCounts =
        ProgramProjection::<Steps, CAPACITY>::IMAGE.role_lowering_counts(
            ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST,
            ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS,
            Self::ROWS,
            Self::OPERATIONS,
        );
    const FACTS: crate::global::role_program::RuntimeRoleFacts =
        crate::global::role_program::RuntimeRoleFacts::from_counts(Self::COUNTS);
    const PLAN: crate::global::role_program::RoleImagePlan =
        crate::global::role_program::RoleImagePlan::from_program(
            (
                ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST,
                ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS,
            ),
            Self::FACTS,
            (Self::ROWS, Self::OPERATIONS),
        );
    const BLOB_LEN: usize = Self::PLAN.blob_len();
    const OPERATIONS: &'static crate::global::role_program::OperationIndex<CAPACITY> =
        &crate::global::role_program::OperationIndex::new(
            (
                ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST,
                ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS,
            ),
            Self::ROWS,
        );

    #[cfg(hibana_profile)]
    fn profile_emit_bytes<const N: usize>() -> bool {
        let build = core::hint::black_box(&Self::PLAN).build_if_fits::<N, CAPACITY>(
            (
                core::hint::black_box(ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST),
                core::hint::black_box(ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS),
            ),
            core::hint::black_box(Self::FACTS),
            (
                core::hint::black_box(Self::ROWS),
                core::hint::black_box(Self::OPERATIONS),
            ),
        );
        let fits = build.is_some();
        core::hint::black_box(build);
        fits
    }

    const fn image_ref<const N: usize>() -> crate::global::role_program::RoleImageRef {
        let build = match &ActorProjectionBlob::<ACTOR, Steps, CAPACITY, N>::BUILD {
            Some(build) => build,
            None => panic!("role bucket selection"),
        };
        build.image_ref(
            &ProgramProjection::<Steps, CAPACITY>::PROGRAM_REF,
            ACTOR,
            Self::FACTS,
        )
    }

    #[cfg(hibana_profile)]
    fn profile_validate_bytes<const N: usize>() -> bool {
        let Some(build) =
            core::hint::black_box(&ActorProjectionBlob::<ACTOR, Steps, CAPACITY, N>::BUILD)
        else {
            return false;
        };
        let image = build.image_ref(
            core::hint::black_box(&ProgramProjection::<Steps, CAPACITY>::PROGRAM_REF),
            ACTOR,
            core::hint::black_box(Self::FACTS),
        );
        core::hint::black_box(image);
        true
    }

    const BUILT_IMAGE_REF: crate::global::role_program::RoleImageRef = if Self::BLOB_LEN <= 32 {
        Self::image_ref::<32>()
    } else if Self::BLOB_LEN <= 64 {
        Self::image_ref::<64>()
    } else if Self::BLOB_LEN <= 96 {
        Self::image_ref::<96>()
    } else if Self::BLOB_LEN <= 128 {
        Self::image_ref::<128>()
    } else if Self::BLOB_LEN <= 192 {
        Self::image_ref::<192>()
    } else if Self::BLOB_LEN <= 256 {
        Self::image_ref::<256>()
    } else if Self::BLOB_LEN <= 384 {
        Self::image_ref::<384>()
    } else if Self::BLOB_LEN <= 512 {
        Self::image_ref::<512>()
    } else if Self::BLOB_LEN <= 1024 {
        Self::image_ref::<1024>()
    } else if Self::BLOB_LEN <= 2048 {
        Self::image_ref::<2048>()
    } else if Self::BLOB_LEN <= 4096 {
        Self::image_ref::<4096>()
    } else if Self::BLOB_LEN <= 8192 {
        Self::image_ref::<8192>()
    } else if Self::BLOB_LEN <= 16384 {
        Self::image_ref::<16384>()
    } else if Self::BLOB_LEN <= 32768 {
        Self::image_ref::<32768>()
    } else if Self::BLOB_LEN <= COMPACT_DESCRIPTOR_BYTE_CAPACITY {
        Self::image_ref::<{ COMPACT_DESCRIPTOR_BYTE_CAPACITY }>()
    } else if Self::BLOB_LEN <= 131072 {
        Self::image_ref::<131072>()
    } else if Self::BLOB_LEN <= 262144 {
        Self::image_ref::<262144>()
    } else if Self::BLOB_LEN <= 524288 {
        Self::image_ref::<524288>()
    } else if Self::BLOB_LEN <= 1048576 {
        Self::image_ref::<1048576>()
    } else if Self::BLOB_LEN <= ROLE_IMAGE_STORAGE_BYTE_CAPACITY {
        Self::image_ref::<{ ROLE_IMAGE_STORAGE_BYTE_CAPACITY }>()
    } else {
        panic!("role image exceeds compact offset domain")
    };

    const SOURCE_ORDER_VALID: bool = source_order::check_canonical::<ACTOR, Steps, CAPACITY>();

    const IMAGE_REF: crate::global::role_program::RoleImageRef = {
        if !Self::SOURCE_ORDER_VALID {
            panic!("actor projection does not preserve source operation dependencies");
        }
        Self::BUILT_IMAGE_REF
    };
}

impl<const ACTOR: u8, Steps, const CAPACITY: usize, const N: usize>
    ActorProjectionBlob<ACTOR, Steps, CAPACITY, N>
where
    Steps: ProgramShape,
{
    const BUILD: Option<crate::global::role_program::RoleImageBuild<N>> =
        ActorProjection::<ACTOR, Steps, CAPACITY>::PLAN.build_if_fits(
            (
                ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST,
                ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS,
            ),
            ActorProjection::<ACTOR, Steps, CAPACITY>::FACTS,
            (
                ActorProjection::<ACTOR, Steps, CAPACITY>::ROWS,
                ActorProjection::<ACTOR, Steps, CAPACITY>::OPERATIONS,
            ),
        );
}

#[inline(always)]
pub(super) const fn role_projection_image_for<const ROLE: u8, Steps, const CAPACITY: usize>()
-> &'static crate::global::role_program::RoleImageRef
where
    Steps: ProgramShape,
{
    if !ProgramProjection::<Steps, CAPACITY>::IMAGE.contains_role(ROLE) {
        panic!("projected role is outside the choreography role range");
    }
    let () = ProgramProjection::<Steps, CAPACITY>::VALIDATION;
    RoleProjection::<ROLE, Steps, CAPACITY>::IMAGE_REF
}

#[cfg(hibana_profile)]
pub(super) fn profile_local_pass<
    const ROLE: u8,
    Steps: ProgramShape,
    const CAPACITY: usize,
    const PASS: u8,
>() -> bool {
    let run: fn() -> bool = const {
        with_actor!(RoleProjection::<ROLE, Steps, CAPACITY>::ACTOR, |ACTOR| {
            profile_actor_pass::<ACTOR, Steps, CAPACITY, PASS>
        })
    };
    run()
}

#[cfg(hibana_profile)]
fn profile_actor_pass<
    const ACTOR: u8,
    Steps: ProgramShape,
    const CAPACITY: usize,
    const PASS: u8,
>() -> bool {
    let run: fn() -> bool = const {
        match PASS {
            0 => profile_operation_order::<ACTOR, Steps, CAPACITY>,
            1 => profile_role_plan::<ACTOR, Steps, CAPACITY>,
            2 => profile_resident_validation::<ACTOR, Steps, CAPACITY>,
            3 => profile_image_emission::<ACTOR, Steps, CAPACITY>,
            _ => panic!("unknown local projection measurement"),
        }
    };
    run()
}
#[cfg(hibana_profile)]
fn profile_operation_order<const ACTOR: u8, Steps: ProgramShape, const CAPACITY: usize>() -> bool {
    let image = core::hint::black_box(&ActorProjection::<ACTOR, Steps, CAPACITY>::BUILT_IMAGE_REF);
    source_order::check::<Steps, CAPACITY>(image)
}
#[cfg(hibana_profile)]
fn profile_role_plan<const ACTOR: u8, Steps: ProgramShape, const CAPACITY: usize>() -> bool {
    let plan = crate::global::role_program::RoleImagePlan::from_program(
        (
            core::hint::black_box(ProgramProjection::<Steps, CAPACITY>::SOURCE_EFF_LIST),
            core::hint::black_box(ProgramProjection::<Steps, CAPACITY>::SCOPE_FACTS),
        ),
        core::hint::black_box(ActorProjection::<ACTOR, Steps, CAPACITY>::FACTS),
        (
            core::hint::black_box(ActorProjection::<ACTOR, Steps, CAPACITY>::ROWS),
            core::hint::black_box(ActorProjection::<ACTOR, Steps, CAPACITY>::OPERATIONS),
        ),
    );
    plan.blob_len() == ActorProjection::<ACTOR, Steps, CAPACITY>::BLOB_LEN
}
#[cfg(hibana_profile)]
fn profile_resident_validation<const ACTOR: u8, Steps: ProgramShape, const CAPACITY: usize>() -> bool
{
    let emit: fn() -> bool = const {
        match ActorProjection::<ACTOR, Steps, CAPACITY>::BLOB_LEN {
            0..=32 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<32>,
            33..=64 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<64>,
            65..=96 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<96>,
            97..=128 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<128>,
            129..=192 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<192>,
            193..=256 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<256>,
            257..=384 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<384>,
            385..=512 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<512>,
            513..=1024 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<1024>,
            1025..=2048 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<2048>
            }
            2049..=4096 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<4096>
            }
            4097..=8192 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<8192>
            }
            8193..=16384 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<16384>
            }
            16385..=32768 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<32768>
            }
            32769..=COMPACT_DESCRIPTOR_BYTE_CAPACITY => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<
                    { COMPACT_DESCRIPTOR_BYTE_CAPACITY },
                >
            }
            65536..=131072 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<131072>
            }
            131073..=262144 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<262144>
            }
            262145..=524288 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<524288>
            }
            524289..=1048576 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<1048576>
            }
            1048577..=ROLE_IMAGE_STORAGE_BYTE_CAPACITY => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_validate_bytes::<
                    { ROLE_IMAGE_STORAGE_BYTE_CAPACITY },
                >
            }
            _ => panic!("role image exceeds compact offset domain"),
        }
    };
    emit()
}
#[cfg(hibana_profile)]
fn profile_image_emission<const ACTOR: u8, Steps: ProgramShape, const CAPACITY: usize>() -> bool {
    let emit: fn() -> bool = const {
        match ActorProjection::<ACTOR, Steps, CAPACITY>::BLOB_LEN {
            0..=32 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<32>,
            33..=64 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<64>,
            65..=96 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<96>,
            97..=128 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<128>,
            129..=192 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<192>,
            193..=256 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<256>,
            257..=384 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<384>,
            385..=512 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<512>,
            513..=1024 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<1024>,
            1025..=2048 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<2048>,
            2049..=4096 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<4096>,
            4097..=8192 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<8192>,
            8193..=16384 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<16384>,
            16385..=32768 => ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<32768>,
            32769..=COMPACT_DESCRIPTOR_BYTE_CAPACITY => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<
                    { COMPACT_DESCRIPTOR_BYTE_CAPACITY },
                >
            }
            65536..=131072 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<131072>
            }
            131073..=262144 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<262144>
            }
            262145..=524288 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<524288>
            }
            524289..=1048576 => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<1048576>
            }
            1048577..=ROLE_IMAGE_STORAGE_BYTE_CAPACITY => {
                ActorProjection::<ACTOR, Steps, CAPACITY>::profile_emit_bytes::<
                    { ROLE_IMAGE_STORAGE_BYTE_CAPACITY },
                >
            }
            _ => panic!("role image exceeds compact offset domain"),
        }
    };
    emit()
}
