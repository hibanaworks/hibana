use super::*;
use crate::{
    Endpoint,
    g::{self, Msg},
    global::role_program::{BlobPtr, ROLE_IMAGE_ROLL_ENTRY_STRIDE, RoleLocalDirection, project},
};
use std::{boxed::Box, panic::catch_unwind};

mod counts;
mod scan_reference;

fn resource_count(resources: &[u8; 32]) -> usize {
    resources
        .iter()
        .map(|word| word.count_ones() as usize)
        .sum()
}

impl RoleImageRef {
    fn collected_entry_owners<const E: usize>(
        &self,
        rows: &ValidationRows<E>,
        start: usize,
        end: usize,
        resources: &[u8; 32],
    ) -> [Option<u16>; 256] {
        self.source_entry_owners(rows, start, end, resources, resource_count(resources))
    }
}

type Loan = Msg<210, Endpoint<'static, 2>>;
type OtherLoan = Msg<215, Endpoint<'static, 3>>;
type Ask = Msg<211, ()>;
type Reply = Msg<212, ()>;

fn resources(program: &CompiledProgramRef) -> [u8; 32] {
    let mut resources = [0; 32];
    for event in 0..program.columns.atom_count() {
        if let Some(resource) = program.event_endpoint(event) {
            assert!(resource <= program.facts.max_role);
            resources[resource as usize / 8] |= 1 << (resource % 8);
        }
    }
    resources
}

fn compare_all_ranges(image: &RoleImageRef) {
    let rows = ValidationRows::<64>::new(image);
    let resources = resources(image.program);
    let count = image.program.columns.atom_count();
    for start in 0..=count {
        for end in start..=count {
            let actual = image.collected_entry_owners(&rows, start, end, &resources);
            counts::compare_instrumented(image, &rows, start, end, &resources);
            for resource in 0..256 {
                let expected = if resources[resource / 8] & (1 << (resource % 8)) == 0 {
                    None
                } else {
                    image.source_entry_owner(&rows, start, end, resource as u8)
                };
                assert_eq!(
                    actual[resource], expected,
                    "actor {}, source range {start}..{end}, resource {resource}",
                    image.role
                );
            }
            assert_eq!(
                image.collected_entry_owners(&rows, start, end, &[0; 32]),
                [None; 256]
            );
        }
    }
    image.validate_roll_projection(&rows);
    image.validate_roll_projection_reference(&rows);
}

#[test]
fn entry_owners_match_scan_for_local_and_co_resident_rows() {
    let source = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::seq(g::send::<2, 2, Ask>(), g::send::<2, 1, Reply>()).roll(),
            g::send::<1, 0, Loan>(),
        ),
    );
    assert!(g::diagnose(&source).is_none());
    compare_all_ranges(project::<0>(&source).role_image_ref());
    let image = project::<1>(&source).role_image_ref();
    compare_all_ranges(image);
    let rows = ValidationRows::<64>::new(image);
    assert!(matches!(
        rows.directions[rows.bound(1)],
        RoleLocalDirection::Local
    ));
    assert_eq!(rows.bound(3) - rows.bound(2), 2);
    assert_eq!(
        image.collected_entry_owners(&rows, 1, 3, &resources(image.program))[2],
        Some(1)
    );
}

#[test]
fn entry_owners_do_not_skip_a_first_occurrence_without_a_local_side() {
    let source = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::send::<2, 0, Ask>(),
            g::seq(g::send::<1, 3, Loan>(), g::send::<2, 4, Reply>()),
        ),
    );
    assert!(g::diagnose(&source).is_none());
    let image = project::<3>(&source).role_image_ref();
    compare_all_ranges(image);
    let rows = ValidationRows::<64>::new(image);
    let resources = resources(image.program);
    assert_eq!(
        image.collected_entry_owners(&rows, 1, 4, &resources)[2],
        None
    );
    assert_eq!(
        image.collected_entry_owners(&rows, 3, 4, &resources)[2],
        Some(3)
    );
}

#[test]
fn entry_owners_preserve_endpoint_payload_priority_over_receiver() {
    let invalid = g::seq(g::send::<0, 1, Loan>(), g::send::<1, 2, Loan>());
    assert_eq!(
        g::diagnose(&invalid).unwrap().problem,
        g::ProjectionProblem::EndpointIsItsOwnCarrier
    );
    let source = g::send::<0, 1, Loan>();
    assert!(g::diagnose(&source).is_none());
    let original = project::<1>(&source).role_image_ref();
    compare_all_ranges(original);
    let rows = ValidationRows::<64>::new(original);
    assert_eq!(rows.len, 1);
    assert!(matches!(rows.directions[0], RoleLocalDirection::Recv));

    // The public source check above rejects this shape. Corrupt only the
    // source receiver in a test copy to isolate the old helper's priority:
    // a receiver-only row must not satisfy the Endpoint payload's sender side.
    let mut program = *original.program;
    let mut bytes = Box::new([0u8; 2048]);
    let len = program.blob.len();
    assert!(len <= bytes.len());
    for (offset, byte) in bytes[..len].iter_mut().enumerate() {
        *byte = program.blob.byte_at(offset);
    }
    bytes[program.columns.atoms().offset as usize + 1] = 2;
    program.blob = BlobPtr::from_array(Box::leak(bytes), len);
    let image = RoleImageRef {
        program: Box::leak(Box::new(program)),
        role: original.role,
        facts: original.facts,
        columns: original.columns,
        blob: original.blob,
        first_active_lane: original.first_active_lane,
        route_index_start: original.route_index_start,
        lookup_indexes: original.lookup_indexes,
    };
    assert_eq!(image.program.event_roles(0), (0, 2));
    assert_eq!(image.program.event_endpoint(0), Some(2));
    assert_eq!(image.source_entry_owner(&rows, 0, 1, 2), None);
    assert_eq!(
        image.collected_entry_owners(&rows, 0, 1, &resources(image.program))[2],
        None
    );
}

#[test]
fn entry_owners_keep_conditional_actor_references_and_resource_255() {
    type Left = Msg<1, Endpoint<'static, 255>>;
    type Right = Msg<2, Endpoint<'static, 255>>;
    let source = g::seq(
        g::route(
            g::seq(g::send::<0, 1, Left>(), g::send::<0, 2, Msg<3, ()>>()),
            g::seq(g::send::<0, 2, Right>(), g::send::<0, 1, Msg<4, ()>>()),
        )
        .resolve::<701>(),
        g::send::<255, 3, Msg<5, u32>>(),
    );
    assert!(g::diagnose(&source).is_none());
    compare_all_ranges(project::<0>(&source).role_image_ref());
    compare_all_ranges(project::<1>(&source).role_image_ref());
    compare_all_ranges(project::<2>(&source).role_image_ref());
    compare_all_ranges(project::<3>(&source).role_image_ref());
    compare_all_ranges(project::<254>(&source).role_image_ref());
    let image = project::<1>(&source).role_image_ref();
    let rows = ValidationRows::<64>::new(image);
    let reference = image.program.actor_binding_at(4).unwrap()[0];
    assert!(reference >= 256);
    assert_eq!(
        image.collected_entry_owners(&rows, 4, 5, &resources(image.program))[255],
        Some(reference)
    );
}

#[test]
fn entry_owners_keep_physical_actor_255_without_a_sentinel_collision() {
    let source = g::seq(
        g::send::<0, 255, Loan>(),
        g::seq(
            g::seq(g::send::<2, 255, Ask>(), g::send::<255, 2, Reply>()).roll(),
            g::send::<255, 0, Loan>(),
        ),
    );
    assert!(g::diagnose(&source).is_none());
    let image = project::<255>(&source).role_image_ref();
    compare_all_ranges(image);
    let rows = ValidationRows::<64>::new(image);
    assert_eq!(
        image.collected_entry_owners(&rows, 1, 3, &resources(image.program))[2],
        Some(255)
    );
}

#[test]
fn entry_owners_preserve_parallel_omitted_and_nested_rolls_without_delegation() {
    let source = g::seq(
        g::par(
            g::send::<0, 1, Ask>().roll().roll(),
            g::send::<2, 3, Reply>().roll(),
        ),
        g::send::<3, 2, Msg<216, ()>>(),
    );
    assert!(g::diagnose(&source).is_none());
    let image = project::<0>(&source).role_image_ref();
    assert!(image.program.actor_binding_at(0).is_none());
    compare_all_ranges(image);
    compare_all_ranges(project::<2>(&source).role_image_ref());
}

fn with_mutated_byte(original: &RoleImageRef, offset: usize, mask: u8) -> RoleImageRef {
    let mut bytes = Box::new([0u8; 2048]);
    let len = original.columns.blob_len();
    assert!(len <= bytes.len());
    for (offset, byte) in bytes[..len].iter_mut().enumerate() {
        *byte = original.blob.byte_at(offset);
    }
    bytes[offset] ^= mask;
    let bytes = Box::leak(bytes);
    RoleImageRef {
        program: original.program,
        role: original.role,
        facts: original.facts,
        columns: original.columns,
        blob: BlobPtr::from_array(bytes, len),
        first_active_lane: original.first_active_lane,
        route_index_start: original.route_index_start,
        lookup_indexes: original.lookup_indexes,
    }
}

#[test]
fn entry_validator_preserves_resource_order_and_rejection_of_corrupt_rows() {
    let source = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::send::<0, 1, OtherLoan>(),
            g::seq(
                g::seq(g::send::<2, 1, Ask>(), g::send::<3, 1, Reply>()).roll(),
                g::seq(g::send::<1, 0, Loan>(), g::send::<1, 0, OtherLoan>()),
            ),
        ),
    );
    assert!(g::diagnose(&source).is_none());
    let image = project::<1>(&source).role_image_ref();
    compare_all_ranges(image);
    assert_eq!(image.roll_entry_view(0).0, 2);
    assert_eq!(image.roll_entry_view(1).0, 3);
    let rows = ValidationRows::<64>::new(image);
    let first = image.columns.roll_entry_ranges().offset as usize;
    let end = image
        .columns
        .roll_entry_views()
        .end_offset(ROLE_IMAGE_ROLL_ENTRY_STRIDE);
    let mut rejected = 0;
    for offset in first..end {
        for bit in 0..8 {
            let changed = with_mutated_byte(image, offset, 1 << bit);
            let expected =
                catch_unwind(|| changed.validate_roll_projection_reference(&rows)).is_ok();
            let actual = catch_unwind(|| changed.validate_roll_projection(&rows)).is_ok();
            assert_eq!(actual, expected, "byte {offset}, bit {bit}");
            rejected += usize::from(!actual);
        }
    }
    assert!(rejected > 0);
}
