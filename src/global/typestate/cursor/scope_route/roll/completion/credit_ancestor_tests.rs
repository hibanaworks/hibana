//! Frozen all-scope search against the actual sealed-image cursor query.
use super::EventCursor;
use crate::{
    g,
    global::{role_program::project, typestate::cursor::validated_metadata_tests::with_rows},
};

fn compare(image: &'static crate::global::role_program::RoleImageRef) -> (usize, usize, u64, u64) {
    let mut observations = 0;
    let mut equal_spans = 0;
    let mut scan_work = 0;
    let mut ancestor_work = 0;
    with_rows(image, |cursor| {
        let count = cursor.local_steps_len();
        assert!(
            count <= 6,
            "the exhaustive cursor fixture must remain bounded"
        );
        let scopes: std::vec::Vec<_> = (0..image.footprint().roll_scope_count)
            .map(|slot| cursor.machine().roll_scope_row_by_slot(slot).unwrap())
            .collect();
        let routes: std::vec::Vec<_> = (0..image.footprint().route_scope_count)
            .map(|slot| image.route_scope_by_slot(slot).unwrap())
            .collect();
        for &(child, child_row) in &scopes {
            assert!(child_row.start() < child_row.end());
            let mut expected: std::vec::Vec<_> = scopes
                .iter()
                .copied()
                .filter_map(|(parent, row)| {
                    (!parent.same(child)
                        && EventCursor::roll_rows_nested_within((child, child_row), (parent, row)))
                    .then_some(parent.raw())
                })
                .collect();
            let mut actual: std::vec::Vec<_> = cursor
                .program_ref()
                .source_roll_parents(child)
                .map(|parent| {
                    let row = cursor.machine().roll_scope_row(parent).unwrap();
                    equal_spans += usize::from(row == child_row);
                    parent.raw()
                })
                .collect();
            expected.sort_unstable();
            actual.sort_unstable();
            assert_eq!(actual, expected, "exact projected parents of {child:?}");
        }
        if image.footprint().borrow_epoch_count == 0 {
            return;
        }
        for choices in 0..3usize.pow(routes.len() as u32) {
            let selected = |scope| {
                let slot = routes.iter().position(|&candidate| candidate == scope)?;
                match choices / 3usize.pow(slot as u32) % 3 {
                    0 => None,
                    1 => Some(0),
                    _ => Some(1),
                }
            };
            for bits in 0..1usize << count {
                for index in 0..count {
                    if bits & (1 << index) == 0 {
                        cursor.clear_local_event_done(index);
                    } else {
                        cursor.mark_local_event_done(index);
                    }
                }
                for credits in 0..1usize << scopes.len() {
                    for (slot, &(scope, _)) in scopes.iter().enumerate() {
                        cursor.set_completed_roll_credits(
                            scope,
                            u64::from(credits & (1 << slot) != 0),
                        );
                    }
                    for encoded_entry in 0usize..=count {
                        let entry = encoded_entry.checked_sub(1);
                        for &(child, _) in &scopes {
                            let state = cursor.completed_event_words().to_vec();
                            let expected =
                                cursor.roll_credit_scan_reference(child, entry, &mut |scope| {
                                    selected(scope)
                                });
                            let before = cursor.roll_credit_work();
                            let actual =
                                cursor.roll_reset_retains_credit(child, entry, &mut |scope| {
                                    selected(scope)
                                });
                            let after = cursor.roll_credit_work();
                            assert_eq!(
                                actual, expected.0,
                                "child={child:?}, bits={bits}, credits={credits}, choices={choices}, entry={entry:?}"
                            );
                            assert_eq!(
                                cursor.completed_event_words(),
                                state,
                                "credit discovery may not mutate its frozen progress cut"
                            );
                            assert!(
                                after.1 - before.1
                                    <= cursor.program_ref().source_roll_parents(child).count()
                                        as u64
                            );
                            observations += 1;
                            scan_work += expected.1;
                            ancestor_work += after.1 - before.1;
                        }
                    }
                }
            }
        }
    });
    (observations, equal_spans, scan_work, ancestor_work)
}

#[test]
fn credit_parent_links_preserve_every_completion_credit_entry_and_choice_cut() {
    let separated = g::seq(
        g::send::<4, 5, g::Msg<1, ()>>().roll(),
        g::seq(
            g::par(
                g::send::<0, 1, g::Msg<2, ()>>().roll().roll(),
                g::send::<0, 1, g::Msg<3, ()>>().roll(),
            )
            .roll(),
            g::send::<0, 1, g::Msg<4, ()>>().roll(),
        ),
    );
    let choice = g::par(
        g::route(
            g::send::<0, 1, g::Msg<5, ()>>(),
            g::send::<0, 1, g::Msg<6, ()>>(),
        )
        .roll(),
        g::send::<0, 1, g::Msg<7, ()>>().roll(),
    )
    .roll();
    type Loan = g::Msg<8, crate::Endpoint<'static, 2>>;
    let delegated = g::seq(
        g::send::<0, 1, Loan>(),
        g::seq(
            g::par(
                g::send::<2, 1, g::Msg<9, ()>>().roll().roll(),
                g::send::<1, 3, g::Msg<10, ()>>().roll(),
            )
            .roll(),
            g::send::<1, 0, Loan>(),
        ),
    );
    let results = [
        compare(project::<0>(&separated).role_image_ref()),
        compare(project::<1>(&separated).role_image_ref()),
        compare(project::<4>(&separated).role_image_ref()),
        compare(project::<0>(&choice).role_image_ref()),
        compare(project::<1>(&choice).role_image_ref()),
        compare(project::<0>(&delegated).role_image_ref()),
        compare(project::<1>(&delegated).role_image_ref()),
        compare(project::<2>(&delegated).role_image_ref()),
        compare(project::<3>(&delegated).role_image_ref()),
    ];
    assert!(results.iter().map(|result| result.0).sum::<usize>() > 10_000);
    assert!(results.iter().map(|result| result.1).sum::<usize>() > 0);
    let scan = results.iter().map(|result| result.2).sum::<u64>();
    let ancestors = results.iter().map(|result| result.3).sum::<u64>();
    assert!(
        ancestors < scan,
        "the actual candidate search must remove work"
    );
    std::println!(
        "credit-parent-cuts\tobservations={}\tscanned={scan}\tancestors={ancestors}",
        results.iter().map(|result| result.0).sum::<usize>()
    );
}

#[test]
fn a_successful_outer_parent_can_cost_one_scan_but_two_ancestor_candidates() {
    let global = g::par(
        g::send::<0, 1, g::Msg<20, ()>>().roll().roll(),
        g::send::<0, 1, g::Msg<21, ()>>(),
    )
    .roll();
    let program = project::<0>(&global);
    with_rows(program.role_image_ref(), |cursor| {
        assert_eq!(cursor.local_steps_len(), 2);
        assert_eq!(program.role_image_ref().footprint().borrow_epoch_count, 3);
        let scopes: std::vec::Vec<_> = (0..3)
            .map(|slot| cursor.machine().roll_scope_row_by_slot(slot).unwrap())
            .collect();
        let child = scopes[2].0;
        assert_eq!(scopes[1].1, scopes[2].1);
        for index in 0..2 {
            cursor.mark_local_event_done(index);
        }
        let frozen = cursor.completed_event_words().to_vec();
        let scanned = cursor.roll_credit_scan_reference(child, Some(0), &mut |_| None);
        let before = cursor.roll_credit_work();
        let linked = cursor.roll_reset_retains_credit(child, Some(0), &mut |_| None);
        let after = cursor.roll_credit_work();
        assert_eq!(scanned, (true, 1));
        assert!(linked);
        assert_eq!(after.0 - before.0, 1);
        assert_eq!(after.1 - before.1, 2);
        assert_eq!(cursor.completed_event_words(), frozen);
        std::println!("credit-parent-short-circuit\tscanned=1\tancestors=2");
    });
}
