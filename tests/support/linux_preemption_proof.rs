// Compiled inside the existing generated-protocol test harness. The scenario,
// snapshots, TCP wire logic and Lean serializer are shared with macOS.
#[path = "network_inbox.rs"]
mod inbox;
use inbox::{Broker, NetworkTransport, Process};

#[path = "../../src/g/role_projection/tests/native/preemption/program.rs"]
mod preemption_program;
#[path = "../../src/g/role_projection/tests/native/network/preemption.rs"]
mod preemption;
