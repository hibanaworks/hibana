use super::{
    super::CompiledProgramRef,
    fixtures::{COLUMNS, OWNERSHIP, PROGRAM, SOURCE, SUMMARY, encoded_bytes},
};
use crate::global::{
    compiled::images::{ProgramImageBytes, ProgramImagePlan},
    const_dsl::{ScopeId, ScopeKind},
};

mod source_order;

#[test]
fn a_route_choice_excludes_only_resources_confined_to_its_other_arm_in_this_visit() {
    use crate::{Endpoint, g, global::compiled::lowering::CompiledProgramImage};
    type Loan = g::Msg<1, Endpoint<'static, 7>>;
    type Work = g::Msg<2, ()>;
    type Lend = g::Seq<g::Send<0, 1, Loan>, g::Send<1, 0, Loan>>;
    type Inner = g::Roll<g::Route<Lend, g::Send<0, 2, Work>>>;
    type Steps = g::Roll<g::Seq<g::Route<Inner, g::Send<0, 3, Work>>, g::Send<0, 4, Work>>>;
    const SOURCE: g::ProgramSourceData<32> = g::ProgramSourceData::lower::<Steps>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<512> =
        ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()).expect("test image fits");
    let image = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    let outer = image.source_roll_containing(0, 5).unwrap();
    let inner = image.source_roll_containing(0, 3).unwrap();
    assert_ne!(outer, inner);
    for event in 0..5 {
        assert_eq!(image.source_repeating_end(event), Some(5));
    }
    assert_eq!(image.source_repeating_end(5), None);
    // Entering the outer right arm excludes all three ways a role can
    // participate in the other arm (sender, receiver and owned payload).
    for role in [1, 2, 7] {
        assert!(image.source_roll_entry_excludes_role(outer, 3, role));
    }
    for role in [0, 3, 4] {
        assert!(!image.source_roll_entry_excludes_role(outer, 3, role));
    }
    // A later inner visit can choose to lend even when this visit does not.
    assert!(!image.source_roll_entry_excludes_role(outer, 2, 7));
    assert!(image.source_roll_entry_excludes_role(inner, 2, 7));
    // The common continuation implies no choice about the preceding route.
    assert!(!image.source_roll_entry_excludes_role(outer, 4, 7));
}

#[test]
fn packed_repetition_heads_and_parent_links_are_checked_before_publication() {
    use crate::{g, global::compiled::lowering::CompiledProgramImage};
    type Step = g::Send<0, 1, g::Msg<1, ()>>;
    type Steps = g::Seq<g::Roll<Step>, g::Roll<g::Roll<Step>>>;
    const SOURCE: g::ProgramSourceData<16> = g::ProgramSourceData::lower::<Steps>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<256> =
        match ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()) {
            Some(bytes) => bytes,
            None => panic!("repetition index fixture storage"),
        };
    const IMAGE: CompiledProgramRef = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    const fn changed(offset: usize) -> [u8; 256] {
        let mut bytes = [0; 256];
        let base = PLAN.columns().blob_len();
        let mut index = 0;
        while index < base {
            bytes[index] = IMAGE.byte_at(index);
            index += 1;
        }
        index = 0;
        while index < IMAGE.source_order.len() {
            bytes[base + index] = IMAGE.source_order.byte_at(index);
            index += 1;
        }
        bytes[base + offset] ^= 1;
        bytes
    }
    static BAD_ROLL_HEAD: [u8; 256] = changed(3 * 9 + 2 * 2);
    static BAD_BINARY_HEAD: [u8; 256] = changed(3 * 9);
    static BAD_PARENT: [u8; 256] = changed(2 * 9 + 6);
    assert_eq!(IMAGE.source_order.len(), 3 * 9 + 2 * 4);
    for bytes in [&BAD_ROLL_HEAD, &BAD_BINARY_HEAD, &BAD_PARENT] {
        assert!(
            std::panic::catch_unwind(|| {
                CompiledProgramRef::compact(IMAGE.facts, PLAN.columns(), bytes)
            })
            .is_err()
        );
    }
}

#[test]
fn source_order_offsets_preserve_the_full_scope_identifier_domain() {
    use crate::eff::{EffAtom, EventOrigin, EventPayload};
    use crate::global::{
        compiled::{images::PROGRAM_IMAGE_STORAGE_BYTE_CAPACITY, lowering::CompiledProgramImage},
        const_dsl::EffList,
    };
    const SOURCE: EffList<5> = {
        let mut source = EffList::new_partitioned(2, 3, 0);
        let atom = EffAtom {
            from: 0,
            to: 1,
            label: 1,
            payload: EventPayload::Wire(0),
            origin: EventOrigin::User,
            lane: 0,
        };
        source.push_event_mut(atom);
        source.push_event_mut(atom);
        source.push_parallel_scope_mut(ScopeId::parallel(ScopeId::LOCAL_CAPACITY - 1), 0, 1, 2);
        source
    };
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_program(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(&SOURCE);
    static BYTES: ProgramImageBytes<PROGRAM_IMAGE_STORAGE_BYTE_CAPACITY> =
        ProgramImageBytes::from_image(&SOURCE, PLAN.columns());
    const IMAGE: CompiledProgramRef = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    assert!(IMAGE.source_order.len() > u16::MAX as usize);
    assert_eq!(IMAGE.source_parallel_at(0), Some((0, 1, 2)));
    assert!(!IMAGE.source_precedes(0, 1));
    assert_eq!(
        IMAGE.source_precedes(0, 1),
        IMAGE.source_precedes_scan(0, 1)
    );
    assert_eq!(
        IMAGE.source_route_bounds(ScopeId::route(ScopeId::LOCAL_CAPACITY - 1)),
        None
    );
    assert!(!IMAGE.source_precedes(0, usize::MAX));
}

#[test]
fn packed_source_order_checks_ranges_parents_kinds_and_event_heads() {
    static VALID: [u8; 128] = encoded_bytes();
    assert!(PROGRAM.same_image(&CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &VALID)));
    const fn changed(offset: usize) -> [u8; 128] {
        let mut bytes = [0; 128];
        let mut at = 0;
        while at < COLUMNS.blob_len() {
            bytes[at] = PROGRAM.byte_at(at);
            at += 1;
        }
        let mut index = 0;
        while index < PROGRAM.source_order.len() {
            bytes[at + index] = PROGRAM.source_order.byte_at(index);
            index += 1;
        }
        bytes[at + offset] ^= 1;
        bytes
    }
    static BAD_START: [u8; 128] = changed(0);
    static BAD_SPLIT: [u8; 128] = changed(2);
    static BAD_END: [u8; 128] = changed(4);
    static BAD_PARENT: [u8; 128] = changed(6);
    static BAD_KIND: [u8; 128] = changed(8);
    static BAD_HEAD: [u8; 128] = changed(9);
    for bytes in [
        &BAD_START,
        &BAD_SPLIT,
        &BAD_END,
        &BAD_PARENT,
        &BAD_KIND,
        &BAD_HEAD,
    ] {
        assert!(
            std::panic::catch_unwind(|| CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, bytes))
                .is_err()
        );
    }
}

#[test]
fn a_shared_route_preview_is_visible_inside_an_arm_or_around_the_whole_choice() {
    use crate::{g, global::compiled::lowering::CompiledProgramImage};
    type Step = g::Send<0, 1, g::Msg<1, ()>>;
    type Steps = g::Route<g::Seq<g::Route<Step, Step>, Step>, Step>;
    const SOURCE: g::ProgramSourceData<32> = g::ProgramSourceData::lower::<Steps>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<256> =
        match ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()) {
            Some(bytes) => bytes,
            None => panic!("route range fixture storage"),
        };
    const IMAGE: CompiledProgramRef = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    assert!(!IMAGE.has_actor_bindings());
    let markers = SOURCE.eff_list().scope_markers();
    for (scope, left, split, right) in [
        (markers.at(0).scope_id, 0, 3, 4),
        (markers.at(1).scope_id, 0, 1, 2),
    ] {
        for start in 0..=5 {
            for end in 0..=5 {
                let visible = start < end
                    && end <= 4
                    && ((left <= start && end <= split)
                        || (split <= start && end <= right)
                        || (start <= left && right <= end));
                assert_eq!(
                    IMAGE.source_route_visible_from_range(scope, start, end),
                    visible
                );
            }
        }
        assert!(!IMAGE.source_route_visible_from_range(scope, 0, usize::MAX));
    }
    assert!(!IMAGE.source_route_visible_from_range(ScopeId::none(), 0, 1));
    assert!(!IMAGE.source_route_visible_from_range(ScopeId::parallel(0), 0, 1));
}

#[test]
fn source_order_without_scopes_has_no_parallel_regions() {
    use crate::{g, global::compiled::lowering::CompiledProgramImage};

    type Step = g::Send<0, 1, g::Msg<1, ()>>;
    const SOURCE: g::ProgramSourceData<8> = g::ProgramSourceData::lower::<g::Seq<Step, Step>>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<128> =
        ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()).expect("test image fits");
    let image = BYTES.compiled_ref(&SUMMARY, PLAN.columns());

    assert_eq!(image.source_scope_count(), 0);
    assert!(!image.source_range_parallel_to_event(0, 1, 1));
    assert!(!image.source_range_parallel_to_event(1, 2, 0));
}

#[test]
fn source_order_rejects_a_binary_child_crossing_its_parent_split() {
    use crate::g;
    use crate::global::compiled::images::image::columns::PROGRAM_IMAGE_SCOPE_MARKER_STRIDE;
    use crate::global::compiled::{images::SourceOrderIndex, lowering::CompiledProgramImage};

    type Step = g::Send<0, 1, g::Msg<1, ()>>;
    type Steps = g::Par<g::Par<Step, Step>, g::Seq<Step, Step>>;
    const SOURCE: g::ProgramSourceData<16> = g::ProgramSourceData::lower::<Steps>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<256> =
        ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()).expect("test image fits");
    let image = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    let count = image.source_scope_marker_count();
    let markers = PLAN.columns().scope_markers_for(count);
    let stride = PROGRAM_IMAGE_SCOPE_MARKER_STRIDE;
    let offset = |scope, tag| {
        let index = (0..count)
            .find(|&index| {
                image
                    .source_marker_at(index)
                    .is_some_and(|(id, _, marker)| id == scope && marker & 3 == tag)
            })
            .unwrap();
        markers.offset as usize + index * stride
    };
    let inner_exit = offset(ScopeId::parallel(1), 2);
    let outer_split = offset(ScopeId::parallel(0), 1);
    let mut bytes = image.blob.as_slice().to_vec();
    assert!(SourceOrderIndex::<16>::from_bytes(PLAN.columns(), count, &bytes).is_some());
    // Preserve marker order while moving the outer split inside the child.
    assert_eq!(outer_split, inner_exit + stride);
    bytes[outer_split..outer_split + 2].copy_from_slice(&1u16.to_le_bytes());
    bytes[inner_exit..outer_split + stride].rotate_left(stride);
    assert!(SourceOrderIndex::<16>::from_bytes(PLAN.columns(), count, &bytes).is_none());
}

#[test]
fn source_order_matches_the_typed_tree_at_nested_and_adjacent_boundaries() {
    use crate::{
        g,
        global::compiled::{images::SourceOrderIndex, lowering::CompiledProgramImage},
    };

    type Message = g::Msg<2, ()>;
    type Step = g::Send<0, 1, Message>;
    type Pair = g::Seq<Step, Step>;
    type Choice = g::Resolve<g::Route<Pair, Step>, 11>;
    type Steps = g::Seq<
        g::Par<g::Seq<Choice, Step>, g::Roll<g::Par<Step, Pair>>>,
        g::Seq<Choice, g::Par<Step, Step>>,
    >;
    const SOURCE: g::ProgramSourceData<64> = g::ProgramSourceData::lower::<Steps>();
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_source(&SOURCE);
    const SUMMARY: CompiledProgramImage = CompiledProgramImage::scan_const(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<512> =
        match ProgramImageBytes::from_source_if_fits(&SOURCE, PLAN.columns()) {
            Some(bytes) => bytes,
            None => panic!("nested source order fixture storage"),
        };
    const IMAGE: CompiledProgramRef = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
    const INDEX: SourceOrderIndex<64> = match SourceOrderIndex::from_program(&IMAGE) {
        Some(index) => index,
        None => panic!("nested source order index"),
    };
    let tree = &<Steps as g::ProgramShape>::SOURCE_NODE;
    let markers = SOURCE.eff_list().scope_markers();
    for offset in 0..=tree.event_count() {
        let expected: std::vec::Vec<_> = (0..markers.len())
            .filter(|&index| markers.at(index).offset() == offset)
            .collect();
        assert_eq!(
            IMAGE
                .source_markers_at(offset)
                .collect::<std::vec::Vec<_>>(),
            expected
        );
    }
    assert!(IMAGE.source_markers_at(usize::MAX).is_empty());
    for before in 0..tree.event_count() {
        for after in 0..tree.event_count() {
            assert_eq!(
                IMAGE.source_precedes(before, after),
                tree.before(before, after),
                "source pair {before} -> {after}"
            );
            assert_eq!(INDEX.before(before, after), tree.before(before, after));
        }
        assert!(!IMAGE.source_precedes(before, tree.event_count()));
        assert!(!IMAGE.source_precedes(usize::MAX, before));
        assert!(!INDEX.before(before, tree.event_count()));
        assert!(!INDEX.before(usize::MAX, before));
    }
}

#[test]
fn actor_selection_uses_the_exact_choice_and_never_guesses_an_unknown_holder() {
    for actor in 0..=u8::MAX {
        assert_eq!(
            PROGRAM.selected_actor(u16::from(actor), &mut |_| None),
            Some(actor)
        );
    }
    for arm in 0..=1 {
        assert_eq!(
            PROGRAM.selected_actor(256, &mut |scope| {
                assert_eq!(scope, ScopeId::route(0));
                Some(arm)
            }),
            Some(arm + 1)
        );
    }
    assert_eq!(PROGRAM.selected_actor(256, &mut |_| None), None);
}

#[test]
fn owned_count_coverage_reads_the_checked_header_and_rejects_drift() {
    let events = SOURCE.eff_list().len();
    let scopes = SOURCE.eff_list().scope_markers().len();
    let resolvers = COLUMNS.route_resolver_count();
    assert!(PROGRAM.covers_source_counts(events, scopes, 0));
    assert!(PROGRAM.covers_source_counts(events, scopes, resolvers));
    assert!(!COLUMNS.covers_source_counts(events, scopes, resolvers));
    assert!(!PROGRAM.covers_source_counts(events + 1, scopes, resolvers));
    assert!(!PROGRAM.covers_source_counts(events, scopes + 1, resolvers));
    assert!(!PROGRAM.covers_source_counts(events, scopes, resolvers + 1));
    assert!(!PROGRAM.covers_source_counts(usize::MAX, scopes, resolvers));
}

#[test]
fn owned_image_uses_the_existing_eight_byte_columns_and_exact_tail() {
    assert_eq!(core::mem::size_of_val(&COLUMNS), 8);
    assert!(PROGRAM.has_actor_bindings());
    assert_eq!(PROGRAM.actor_binding_at(0), Some([0, 1]));
    assert_eq!(PROGRAM.actor_binding_at(1), Some([0, 2]));
    assert_eq!(PROGRAM.actor_binding_at(2), Some([256, 3]));
    assert_eq!(
        PROGRAM.actor_decision_at(0),
        Some((ScopeId::new(ScopeKind::Route, 0), [1, 2]))
    );
    for role in 0..=u8::MAX {
        assert_eq!(
            PROGRAM.initial_actor_for(role),
            if role == 255 { Some(0) } else { None }
        );
    }
    assert!(ProgramImageBytes::<8>::from_source_if_fits(&SOURCE, COLUMNS).is_none());
    assert_eq!(OWNERSHIP.initial.end_offset(2), COLUMNS.blob_len());
}

#[test]
#[should_panic]
fn owned_image_rejects_an_ordinary_header_without_actor_facts() {
    const PLAN: ProgramImagePlan = ProgramImagePlan::from_program(SOURCE.eff_list());
    static BYTES: ProgramImageBytes<128> =
        ProgramImageBytes::from_image(SOURCE.eff_list(), PLAN.columns());
    let _ = BYTES.compiled_ref(&SUMMARY, PLAN.columns());
}

#[test]
#[should_panic]
fn owned_image_rejects_a_cyclic_decision_reference() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        let left = OWNERSHIP.decisions.offset as usize + 2;
        bytes[left] = 0;
        bytes[left + 1] = 1;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn owned_image_rejects_the_reserved_reference() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        let receiver = OWNERSHIP.bindings.offset as usize + 2;
        bytes[receiver] = 255;
        bytes[receiver + 1] = 255;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn owned_image_rejects_an_unmapped_choice_scope() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        bytes[OWNERSHIP.decisions.offset as usize] = 1;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn owned_image_rejects_an_initial_actor_different_from_the_first_sender() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        bytes[OWNERSHIP.initial.offset as usize + 1] = 1;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn owned_image_rejects_scope_counts_outside_its_storage() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        let header = COLUMNS.ownership_header().offset as usize;
        bytes[header] = 255;
        bytes[header + 1] = 255;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn owned_image_rejects_decision_counts_outside_its_storage() {
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        bytes[COLUMNS.ownership_header().offset as usize + 2] = 2;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
#[should_panic]
fn tagged_ownership_image_rejects_invalid_columns_with_wire_payloads() {
    use crate::global::compiled::images::image::columns::PROGRAM_IMAGE_ATOM_STRIDE;
    static BYTES: [u8; 128] = {
        let mut bytes = encoded_bytes();
        let mut event = 0;
        while event < COLUMNS.atom_count() {
            bytes[event * PROGRAM_IMAGE_ATOM_STRIDE + 7] &= 1;
            event += 1;
        }
        let header = COLUMNS.ownership_header().offset as usize;
        bytes[header + 2] = 255;
        bytes[header + 3] = 255;
        bytes
    };
    let _ = CompiledProgramRef::compact(PROGRAM.facts, COLUMNS, &BYTES);
}

#[test]
fn first_endpoint_catalog_matches_independent_prefixes_for_all_roles() {
    let first = PROGRAM.first_endpoint_occurrences();
    for role in 0u16..=255 {
        assert_eq!(
            first[role as usize],
            PROGRAM.first_endpoint_occurrence_reference(role as u8)
        );
    }
    // This fixture transfers role 255 in both alternatives; source occurrence
    // zero is the first transfer even though an actor binding is conditional.
    assert_eq!(first[255], 0);
    assert!(first[..255].iter().all(|&event| event == u16::MAX));
}
