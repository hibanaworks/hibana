use super::super::metadata::{passive_parent_rows_are_coherent, route_scopes_are_sorted};
use super::*;
use std::sync::OnceLock;

#[test]
fn certified_byte_mutations_preserve_every_skipped_fact_and_owner_read() {
    let global = g::route(
        g::route(g::send::<0, 1, Msg<1, ()>>(), g::send::<0, 1, Msg<2, ()>>()),
        g::route(g::send::<0, 1, Msg<3, ()>>(), g::send::<0, 1, Msg<4, ()>>()),
    );
    let projected: RoleProgram<1> = project(&global);
    let original = projected.role_image_ref();
    let columns = original.columns();
    let mut bytes = [0u8; 512];
    assert!(columns.blob_len() <= bytes.len());
    for (offset, byte) in bytes.iter_mut().enumerate().take(columns.blob_len()) {
        *byte = original.blob().byte_at(offset);
    }
    assert!(passive_parent_rows_are_coherent(&bytes, *columns));
    let mut certified = 0usize;
    let mut rejected = 0usize;
    type S<const L: u8> = g::Send<0, 1, Msg<L, ()>>;
    type Steps = g::Route<g::Route<S<1>, S<2>>, g::Route<S<3>, S<4>>>;
    const VALUES: [u8; 6] = [0, 1, 7, 0x7f, 0x80, 0xff];
    const LEN: usize = {
        let columns = g::project_image::<1, Steps>().1.role_image_ref().columns();
        columns.route_scopes.len as usize * ROLE_IMAGE_ROUTE_SCOPE_STRIDE
            + columns.route_scope_conflicts.len as usize * ROLE_IMAGE_CONFLICT_STRIDE
            + columns.route_arms.len as usize * ROLE_IMAGE_ROUTE_ARM_STRIDE
    };
    static CASES: [[OnceLock<[u8; 512]>; VALUES.len()]; LEN] =
        [const { [const { OnceLock::new() }; VALUES.len()] }; LEN];
    let mut scanned = 0;
    for (column, stride) in [
        (columns.route_scopes, ROLE_IMAGE_ROUTE_SCOPE_STRIDE),
        (columns.route_scope_conflicts, ROLE_IMAGE_CONFLICT_STRIDE),
        (columns.route_arms, ROLE_IMAGE_ROUTE_ARM_STRIDE),
    ] {
        for offset in column.offset as usize..column.end_offset(stride) {
            let cases = &CASES[scanned];
            scanned += 1;
            for (j, raw) in VALUES.into_iter().enumerate() {
                let mut changed = bytes;
                changed[offset] = raw;
                if !(route_scopes_are_sorted(&changed, columns.route_scopes)
                    && passive_parent_rows_are_coherent(&changed, *columns))
                {
                    rejected += 1;
                    continue;
                }
                certified += 1;
                let immutable = resident_bytes(&cases[j], changed);
                let view = RoleLaneImage::new(
                    original.lanes().columns,
                    BlobPtr::from_array(immutable, columns.blob_len()),
                );
                for slot in 0..columns.route_scopes.len as usize {
                    assert!(view.route_scope_by_slot(slot).is_some());
                    let owner = view.route_scope_conflict_by_slot(slot);
                    assert!(owner.is_none() || owner.to_conflict().is_some());
                    for arm in 0..2 {
                        if let Some(child) = view.passive_arm_child_ordinal_by_slot(slot, arm) {
                            assert!(view.route_scope_slot(ScopeId::route(child)).is_some());
                        }
                    }
                }
            }
        }
    }
    assert_eq!(scanned, LEN);
    assert!(
        certified > 0 && rejected > 0,
        "mutation test must exercise both outcomes"
    );
}
