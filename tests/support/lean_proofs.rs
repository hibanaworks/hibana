// Exercise the same production cursor exporter used by the library regressions.
#[path = "../../src/test_support/lean_cursor_harness.rs"]
mod cursor;

mod retained_child {
    use crate::{
        endpoint::proof_snapshot::actor_snapshot,
        g,
        global::compiled::images::RoleDescriptorRef,
        runtime::{SessionKitStorage, ids::SessionId},
        test_support::transport::TestTransport,
    };

    include!("../../src/test_support/retained_child_writes.rs");
}
