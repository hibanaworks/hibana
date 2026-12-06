use super::*;
use crate::{
    Endpoint,
    g::{self, Msg},
    global::{
        const_dsl::ReentryMark,
        role_program::{RoleImageRef, project},
        typestate::cursor::validated_metadata_tests::with_rows,
    },
};

fn admission(value: super::super::super::ConflictAdmission) -> (u8, ScopeId, u8) {
    use super::super::super::ConflictAdmission;
    match value {
        ConflictAdmission::Allowed => (0, ScopeId::none(), 0),
        ConflictAdmission::Excluded { scope, arm } => (1, scope, arm),
        ConflictAdmission::Invalid => (2, ScopeId::none(), 0),
    }
}

fn compare(rows: &'static RoleImageRef) -> [u64; 3] {
    let mut result = [0; 3];
    with_rows(rows, |cursor| {
        let mut scopes: std::vec::Vec<_> = (0..rows.footprint().route_scope_count)
            .map(|slot| rows.route_scope_by_slot(slot).unwrap())
            .collect();
        let missing = (0..ScopeId::LOCAL_CAPACITY)
            .rev()
            .map(ScopeId::route)
            .find(|scope| !scopes.contains(scope))
            .unwrap();
        scopes.push(missing);
        let mut conflicts = std::vec![
            PackedEventConflict::none(),
            PackedEventConflict::none().with_route_reentry(ReentryMark::Reentrant)
        ];
        for &scope in &scopes {
            for arm in 0..=1 {
                let row = PackedEventConflict::route_arm(scope, arm);
                conflicts.extend([row, row.with_route_reentry(ReentryMark::Reentrant)]);
            }
        }
        let targets: std::vec::Vec<_> = scopes
            .iter()
            .copied()
            .chain([ScopeId::none(), ScopeId::roll_scope(0)])
            .collect();
        for &preview in &conflicts {
            let mut cache = PreviewConflictQuery::new(cursor, preview);
            for target in targets
                .iter()
                .chain(targets.iter().rev())
                .chain(targets.iter())
            {
                assert_eq!(
                    cache.arm_for(*target),
                    reference(cursor, preview, *target).0
                );
            }
            for &conflict in &conflicts {
                for seed in 0..8usize {
                    let mut actual_trace = std::vec::Vec::new();
                    let mut actual_state = seed;
                    let actual = cursor.event_conflict_row_admission_with_preview(
                        conflict,
                        preview,
                        &mut |scope| {
                            actual_trace.push(scope);
                            let next = actual_state % 4;
                            actual_state += 1;
                            if next == 0 {
                                None
                            } else {
                                Some((next - 1) as u8)
                            }
                        },
                    );
                    let mut expected_trace = std::vec::Vec::new();
                    let mut expected_state = seed;
                    let expected = cursor.admission_from_route_guards(conflict, |scope| {
                        expected_trace.push(scope);
                        let next = expected_state % 4;
                        expected_state += 1;
                        if next == 0 {
                            reference(cursor, preview, scope).0
                        } else {
                            Some((next - 1) as u8)
                        }
                    });
                    assert_eq!(admission(actual), admission(expected));
                    assert_eq!(actual_trace, expected_trace);
                    assert_eq!(actual_state, expected_state);
                }
            }
        }
        let [old, cached, queries] = cursor.preview_query_work();
        assert!(queries != 0);
        assert!(cached <= old);
        result = [old, cached, queries];
    });
    result
}

fn report(case: &str, runs: &[[u64; 3]]) {
    let totals: [u64; 3] = core::array::from_fn(|index| runs.iter().map(|run| run[index]).sum());
    std::println!(
        "HIBANA_PREVIEW_METADATA_WORK={{\"kind\":\"direct_cursor\",\"case\":\"{case}\",\"comparisons\":{},\"old_source_lookups\":{},\"new_source_lookups\":{},\"callback_trace_equal\":true}}",
        totals[2],
        totals[0],
        totals[1]
    );
}

#[test]
fn preview_metadata_preserves_stateful_callbacks_and_arbitrary_preview_decisions() {
    let source = g::seq(
        g::route(
            g::route(
                g::route(g::send::<0, 1, Msg<1, ()>>(), g::send::<0, 1, Msg<2, ()>>()),
                g::send::<0, 1, Msg<3, ()>>(),
            ),
            g::send::<0, 1, Msg<4, ()>>(),
        )
        .roll(),
        g::par(g::send::<0, 1, Msg<5, ()>>(), g::send::<2, 3, Msg<6, ()>>()),
    );
    report(
        "stateful_callbacks",
        &[
            compare(project::<0>(&source).role_image_ref()),
            compare(project::<1>(&source).role_image_ref()),
            compare(project::<2>(&source).role_image_ref()),
            compare(project::<3>(&source).role_image_ref()),
        ],
    );
}

#[test]
fn preview_metadata_matches_delegated_and_omitted_route_images() {
    type Loan<'r> = Msg<9, Endpoint<'r, 3>>;
    let source = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::route(
                g::route(g::send::<3, 2, Msg<1, ()>>(), g::send::<3, 2, Msg<2, ()>>()),
                g::send::<3, 2, Msg<3, ()>>(),
            )
            .roll(),
            g::send::<1, 0, Loan>(),
        ),
    );
    report(
        "delegated_omitted_routes",
        &[
            compare(project::<0>(&source).role_image_ref()),
            compare(project::<1>(&source).role_image_ref()),
            compare(project::<2>(&source).role_image_ref()),
        ],
    );
}

#[test]
fn preview_metadata_reads_one_source_interval_per_unknown_nested_walk() {
    let source = g::route(
        g::route(
            g::route(
                g::route(g::send::<0, 1, Msg<1, ()>>(), g::send::<0, 1, Msg<2, ()>>()),
                g::send::<0, 1, Msg<3, ()>>(),
            ),
            g::send::<0, 1, Msg<4, ()>>(),
        ),
        g::send::<0, 1, Msg<5, ()>>(),
    );
    with_rows(project::<1>(&source).role_image_ref(), |cursor| {
        let conflict = cursor.event_conflict_for_index(0);
        let before = cursor.preview_query_work();
        let result =
            cursor.event_conflict_row_admission_with_preview(conflict, conflict, &mut |_| None);
        let after = cursor.preview_query_work();
        assert_eq!(admission(result).0, 0);
        assert_eq!(
            [
                after[0] - before[0],
                after[1] - before[1],
                after[2] - before[2]
            ],
            [3, 1, 4]
        );
        std::println!(
            "HIBANA_PREVIEW_METADATA_WORK={{\"kind\":\"direct_cursor\",\"case\":\"nested_unknown\",\"comparisons\":4,\"old_source_lookups\":3,\"new_source_lookups\":1,\"callback_trace_equal\":true}}"
        );
        let before = cursor.preview_query_work();
        let result =
            cursor.event_conflict_row_admission_with_preview(conflict, conflict, &mut |_| Some(2));
        assert_eq!(admission(result).0, 1);
        assert_eq!(cursor.preview_query_work(), before);
    });
}
