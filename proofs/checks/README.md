# Implementation checks

These checks are grouped by the part of Hibana they model. Paths in the tables
refer to the current implementation. The Lean files prove mathematical
properties of those algorithms. Production tests and generated-input checks
exercise their connection to Rust. A model theorem alone is not a proof that
every Rust execution follows it.

The shared [encoding laws](image/encoding/Fields.lean) cover the full wire header,
owned envelope, route-row fields, role bitmaps and packed compiler-table addresses.
They are checked once by the projection runner.

## Projection

| Checks | Implementation and property |
| --- | --- |
| [endpoint-delegation](projection/endpoint-delegation/README.md) | [`g/source`](../../src/g/source): initial ownership, transfers, branch knowledge and actor order |
| [compiler-participant-mask](projection/compiler-participant-mask) | [`seal.rs`](../../src/global/compiled/lowering/seal.rs): exact set of participating roles |
| [Route observers](projection/compiler-route-observers/RouteObservers.lean) | [`seal.rs`](../../src/global/compiled/lowering/seal.rs): first-selector information preserves the observer validation result |
| [Actor image sharing](projection/compiler-actor-sharing/ActorProjectionSharing.lean), [source agreement](projection/compiler-actor-sharing/CanonicalSourceAgreement.lean) | [`role_projection.rs`](../../src/g/role_projection.rs): roles of one actor share an immutable projection while retaining their requested view; each actor still checks local order |
| [Known owners](projection/compiler-fixed-owners/FixedOwnerPrefixes.lean), [roll entry](projection/compiler-entry-owners/EntryOwnerRefinement.lean), [causal search](projection/compiler-origin-prune/OriginPrune.lean) | [`ownership/actors.rs`](../../src/g/source/ownership/actors.rs) and [`reentry.rs`](../../src/g/source/ownership/actors/reentry.rs): reuse resolved ownership facts and skip origins outside a possible causal path |
| [Image scans](projection/compiler-image-scans/ImageScans.lean), [parallel masks](projection/compiler-image-scans/ParallelMaskScan.lean) | [`image_impl`](../../src/global/role_program/image_impl): dependency lane unions, first endpoint occurrences and grouped mask validation |
| [passive-child-window](projection/passive-child-window) | [`seal/passive_child.rs`](../../src/global/compiled/lowering/seal/passive_child.rs): lower bounds with duplicate offsets |
| [projection-conflict-reuse](projection/projection-conflict-reuse) | [`projection.rs`](../../src/global/role_program/image_impl/projection.rs): reuse of an immutable conflict calculation preserves results and errors |
| [projection-diagnostics](projection/projection-diagnostics) | [`g/diagnostic.rs`](../../src/g/diagnostic.rs): rejected protocol classifications |
| [lane-allocation](projection/lane-allocation) | [`allocation.rs`](../../src/global/const_dsl/allocation.rs): lane remapping within choice arms and parallel-local communication directions |
| [message-identity](projection/message-identity) | [`event_rows.rs`](../../src/global/role_program/image_impl/event_rows.rs), [`FrameHeader`](../../src/transport.rs) and [`DescriptorImage`](../lean/Hibana/DescriptorImage.lean): static source positions distinguish message sites |
| [explicit-resource-join](projection/explicit-resource-join) | [`g/source/ownership.rs`](../../src/g/source/ownership.rs): independent resource work and its join |

`.github/scripts/check_implementation_proofs.sh` runs the participant,
passive-child, conflict-reuse, lane and framed-message identity checks.
The common Lean model and generated public projection tests separately compare
wire identities with source positions. Repeated visits to one site share an
identity and require FIFO delivery, nonduplication and run isolation.

## Protocol images

| Checks | Implementation and property |
| --- | --- |
| [arm-row-index](image/arm-row-index) | [`lane_image.rs`](../../src/global/role_program/image_impl/lane_image.rs): packed arm fields and bounds |
| [passive-parent-index](image/passive-parent-index) | [`metadata/passive_parent.rs`](../../src/global/role_program/image_impl/metadata/passive_parent.rs): parent lookup preserves checked scan results |
| [route-index](image/route-index) | [`metadata/route_index.rs`](../../src/global/role_program/image_impl/metadata/route_index.rs): route lookup, invalid keys and duplicates. [`program_ref/actors.rs`](../../src/global/compiled/images/image/program_ref/actors.rs): ancestor-arm queries from checked source intervals. [`blob_image/route_topology.rs`](../../src/global/role_program/image_impl/blob_image/route_topology.rs) and [`ref_access/route_topology.rs`](../../src/global/role_program/image_impl/ref_access/route_topology.rs): source-grammar interpolation and conditional compressed-entry models, with a bounded independent Rust source-shape checker; Rust serialization and source-marker correspondence remain separate checks. [`decision_state.rs`](../../src/endpoint/kernel/decision_state.rs) and [`commit_delta.rs`](../../src/endpoint/kernel/core/commit_delta.rs): complete ancestor chains, direct lookup by path length, unique scopes and the suffix owned by a new enclosing visit |
| [operation-index](image/operation-index) | [`ref_access/validation.rs`](../../src/global/role_program/image_impl/ref_access/validation.rs): independent actor-row direction and cardinality checks against checked global bindings. [`ref_access/operation_index.rs`](../../src/global/role_program/image_impl/ref_access/operation_index.rs) and [`cursor/navigation.rs`](../../src/global/typestate/cursor/navigation.rs): exact message keys, candidate ranges and completion filtering; bounded ordinal-certificate checks. [View/lane continuation](image/operation-index/ViewLaneLookup.lean) preserves the inspected rows and skips previously visited index positions |
| [route-column-access](image/route-column-access) | [`lane_image.rs`](../../src/global/role_program/image_impl/lane_image.rs): reads stay within their columns |
| [resolver-index](image/resolver-index) | [`resolver_index.rs`](../../src/global/compiled/images/image/resolver_index.rs), [`route_resolvers.rs`](../../src/global/compiled/images/image/route_resolvers.rs): compiled direct lookup and first-match preservation for sparse, unsorted and duplicate scope IDs |
| [dispatch-subtree](image/dispatch-subtree) | [`first_recv_dispatch.rs`](../../src/global/typestate/cursor/first_recv_dispatch.rs): traversal of the reachable dispatch subtree |

[RadixIndex.lean](image/operation-index/RadixIndex.lean) checks stable radix
scatter for the 17-bit operation and 16-bit view/lane keys in
[`operation_index.rs`](../../src/global/role_program/image_impl/operation_index.rs).
Its packed-operation theorem proves that the reader recovers the sorted row
ordinals from the same modeled byte image, including after writes at or beyond
the following route-index column. The theorem assumes the column bounds and
address separation checked against the current writer and reader.
The radix proofs come from `hibana-const-integrated-radix-index-20261205.zip`
(bundle `22eb73c823aa608fd93c2d7cfcea465835219bd7`). The packed readback proof
uses the current column layout.

[PassiveReceives.lean](image/passive-receive-index/PassiveReceives.lean) proves
that indexing the passive receive candidates inside the two route arms
preserves the ordered targets and the first rejected pair in
[`actors.rs`](../../src/global/const_dsl/receive_lane_causality/actors.rs).
The pointwise Rust check exercises the causal predicate with physical holders
and correlated paths.

## Local execution

[Roll credit ancestry](runtime/rolled-route-ownership/RollCreditAncestors.lean)
proves that a roll enclosing a child in the projected rows is on its source
parent chain, including equal local spans. [Preview metadata](runtime/sealed-route-commit/PreviewMetadata.lean)
checks reuse of immutable source bounds during one guard walk, preserving the
committed-choice callback order. Native Endpoint tests check the runtime
correspondence on nested receives and retained roll credit.

The [tap-commit encoding proof](runtime/tap-commit/Encoding.lean) proves recovery and
injectivity of the actor, view, lane, direction, complete source-event and scope
reentry fields.
Actual Endpoint tests compare the records with 257 repeated message contracts,
delegated operations on separate runtimes, and rejection after frame staging.
Real Endpoint tests also observe inner and outer roll reentry, including a
delegated logical view. Omitting these new records must fail the history tests.
The checks do not reconstruct or certify a complete execution history.

| Checks | Implementation and property |
| --- | --- |
| [event-admission](runtime/event-admission) | [`event_progress.rs`](../../src/global/typestate/cursor/scope_route/event_progress.rs) and [`select_candidates.rs`](../../src/endpoint/kernel/offer/select_candidates.rs): dependency/completion guards and candidate filtering before admission |
| [route-preview-memo](runtime/route-preview-memo) | [`route_preview.rs`](../../src/endpoint/kernel/core/route_preview.rs): exact lookup on hits and misses in an immutable progress snapshot, including page changes and the two-bit field bounds |
| [pending-events](runtime/pending-events) | [`cursor.rs`](../../src/global/typestate/cursor.rs), [`pending_events.rs`](../../src/global/typestate/cursor/pending_events.rs) and [`roll.rs`](../../src/global/typestate/cursor/scope_route/roll.rs): bitmap storage bounds, traversal and selected scope completion |
| [session-fault-prefix](runtime/session-fault-prefix) | [`association.rs`](../../src/rendezvous/association.rs): first live row preserves session fault lookup in the packed association table, including row movement and first-fault publication |
| [recv-lane-census](runtime/recv-lane-census) | [`contract.rs`](../../src/endpoint/kernel/recv/contract.rs): enabled receive lanes |
| [parked-offer](runtime/parked-offer) | [`recv.rs`](../../src/endpoint/kernel/recv.rs): retain a preview's Rx borrow, exclude its FIFO head from new polling, and preserve independent receiving lanes. The public-operation phase table alone does not model this retained I/O ownership; actual Endpoint regressions and Miri cover the Rust integration. |
| [controller-offer](runtime/controller-offer) | [`kernel/offer`](../../src/endpoint/kernel/offer): controller selection, admitted resolver-entry identity, unmade-choice priority, direct-send admission and conflict-chain order |
| [live-descendant-preview](runtime/live-descendant-preview) | [`first_recv_dispatch.rs`](../../src/global/typestate/cursor/first_recv_dispatch.rs): preview follows a live descendant |
| [ordinary-offer-ingress](runtime/ordinary-offer-ingress) | [`kernel/offer`](../../src/endpoint/kernel/offer): ordinary messages preceding a choice |
| [offer-prefix-dependency](runtime/offer-prefix-dependency) | [`kernel/offer`](../../src/endpoint/kernel/offer): preceding communication remains a dependency |
| [parallel-offer-ingress](runtime/parallel-offer-ingress) | [`kernel/offer`](../../src/endpoint/kernel/offer) and [`parallel.rs`](../../src/endpoint/parallel.rs): branch preview, independent fragments and one receive poll per direction in a call |
| [parallel-resolver-progress](runtime/parallel-resolver-progress) | [`decision_resolver`](../../src/endpoint/kernel/core/decision_resolver) and [`parallel.rs`](../../src/endpoint/kernel/core/parallel.rs): independent choices and borrowing a parallel continuation after a completed repetition |
| [nested-resolver-reentry](runtime/nested-resolver-reentry) | [`decision_resolver`](../../src/endpoint/kernel/core/decision_resolver) and [`scope_route/roll`](../../src/global/typestate/cursor/scope_route/roll): nested choices on reentry |
| [roll-reentry-selectors](runtime/roll-reentry-selectors) | [`source validation`](../../src/g/source) and [`send_preview.rs`](../../src/global/typestate/cursor/scope_route/send_preview.rs): distinguish repeated sends from a continuation |
| [roll-continuation-dependency](runtime/roll-continuation-dependency) | [`event_progress.rs`](../../src/global/typestate/cursor/scope_route/event_progress.rs): event membership and prerequisite completion are distinct |
| [rolled-route-ownership](runtime/rolled-route-ownership) | [`scope_route`](../../src/global/typestate/cursor/scope_route): retained choices, visit admission, reset bounds and continuation order |

All standalone Lean modules run through
`.github/scripts/check_implementation_proofs.sh` in the required model gate.
It checks compiled theorem closures, not source tokens or a fixed stdout transcript.
The remaining `check.sh` entry points add actual Rust/model comparisons; they
are not alternative theorem gates. Run them through the resource guard.
The rolled-route check also compares all 128 combinations of completion bits,
retained child completions and entry positions for a three-message parallel
fixture. Its Rust cursor results are compared with `completeAt` in
`ResetAlignment.lean`. The same executable checker requires counterexamples
to both overly strict and overly permissive rules.
This finite comparison supplements the general model lemmas and public
Endpoint tests; it does not establish correspondence for every protocol.

All standalone theorem files share the implementation proof runner above. The common Lean models and generated Rust observations are checked by
`.github/scripts/check_lean_proofs.sh`.
