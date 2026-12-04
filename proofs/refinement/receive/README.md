# Receive traces and interrupted operations

The receive-traces packet contains fixes and proofs for observable Endpoint
behavior when a poll suspends, a callback reenters, or a destructor unwinds.
Its Rust revision is `5780a4d09b528bb0522861e9661cfccb21caa3e9`. The proof
revision `4cf2f61242d9fed96ee32b4c20ae86028c79edec` has the same Rust
source tree, `49cd1e70e90ca34645085729651e87eb4080693c`. The integration
uses the current repository's toolchain and includes a public Endpoint
regression for destroying an independent actor inside a receive callback.

| Boundary | Checked property |
| --- | --- |
| Pending send | A later poll presents the bytes first offered to the transport. The storage model proves preservation of a retained span while other frames are allocated or released. The public transport tests exercise cancellation, payload mutation and concurrent pending sends. |
| Interrupted receive or close | The Endpoint tests exercise staged frames, notification after commit, callback unwind and subsequent polls. The close and retirement models track port ownership as cleanup stops and resumes. |
| Actor destruction | The check emits MIR from the working source and reviews the entire instruction sequence of four selected functions. From just after the optional retirement drain to the first actor destruction call, Lean derives that the live view count is zero and the successful mutable-borrow probe has been released. The ownership theorem uses a projection from the entry allocation and borrow state. |

Run `bash proofs/refinement/receive/check.sh` from the repository root.
The normal Lean model gate also invokes this check. It builds the proof image
from the current compiler output, audits local declarations and runs
`leanchecker` on each module. The input specification for MIR is the reviewed
instruction mapping. The mapper checks the function, operands, fields and calls.
It omits source line and column coordinates when comparing instructions.
A compiler change to those instructions requires review. The new compilation
of the archived Rust changed how two temporary discriminants are consumed and
how four captured reference projections are spelled. The two control-flow
decisions retain their original instructions.

The MIR interpretation and the standard library operations it models are trusted.
Concrete allocation identity, the optional pre-drain, destructor effects after
entry, and the correspondence of all callbacks to the model remain proof
obligations. The packet reports **0 of 12 end-to-end Rust effect classes closed**.
A successful run here establishes the listed properties within their boundaries.

## Accepted owned transfers

`AcceptedTransfer.lean` carries over the accepted-send cut from
`hibana-accepted-transfer-cut-verified-20261204.zip` (SHA-256
`039aa51e60b39b8e58ab71a2fbdea84f991e5eb56967b0105216d84c582bf021`).
It distinguishes transport acceptance, a local fault after acceptance, and
a transport error with uncertain delivery. Under the retained-view and storage
invariants, the model proves which phases can be restored after unwind, when
cancellation is armed, which completion path consumes the plan, and when Drop
can retire the original view. `StoredSendUnlink.lean` proves that dropping a
parked frame unlinks its record from the current slab chain.

The core test `accepted_owned_send_retires_once_after_success_or_local_failure`
presents all three outcomes after an initial Pending. It checks the sender's
first fault, the original tag before and after destruction, the absence of
transport cancellation, and the peer's ability to receive and use the already
delivered Endpoint in a separate runtime. The queue is a finite transport
fixture. The allocation and header correspondence, callback behavior, and
retirement-to-progress refinement for arbitrary Rust executions remain open.
Both imported proof modules are replayed by `check.sh`.

## Receive archive provenance

The supplied `hibana-receive-traces-20261130.zip` has SHA-256
`13d0e66d62b8a18675f1ef0f00bb2f79fc80f2e507e5ee452fd60986cdd7ce7a`.
The complete original Git `proofs` tree is
`1ee8a68ac4b4edeee81bc27d8f65c2aa6b7bd6fd`. In the importing workspace,
`git ls-tree archive/receive-traces-20261130-proofs:refinement` lists
the original proof families, including their version-specific replay inputs.
