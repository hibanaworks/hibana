# Lean models

This package models Hibana protocols and their execution. The definitions in
`Hibana/` are shared by the general theorems, the independent descriptor
checkers and the generated-input checks.

## Physical protocol family

The ordinary production artifact is regenerated and checked with
`bash .github/scripts/check_lean_proofs.sh --production`. This narrower entry
runs the same measured Rust cursor exporter and 491-theorem production audit
used by the full workflow. The source-ordered roster retains 475 original
theorem terms verbatim, states the four refuted structural assertions with
their actual negative polarity, and qualifies the cyclic protocol's physical
projection against source-derived lane and handoff checks. All eight family
entries and the final assumption-indexed production theorem are included.
The exporter writes the structural input beside the qualified theorem family
as `target/lean-proof/GeneratedStructuralLegacy.lean`. The audit compares the
475 retained bodies there and checks the qualified statements against the
committed theorem signatures.

From the repository root, run `bash .github/scripts/check_lean_proofs.sh --physical`
to regenerate the eight-member protocol family from the Rust exporter and check
the 21 declarations in `PhysicalProtocolFamilyGenerated.lean`. The
`--generated` gate also checks this artifact. Each member selects its descriptor
check explicitly. The cyclic member uses the receive-lane coloring model on its
admitted source shape.
The physical-only command compiles the production exporter with the generated-protocol
test harness. It uses the same cursor and serializer as the library test suite.

The physical family audit compares all printed theorem types with the committed
claim surface. Seventeen declarations use kernel proofs. Four depend on the
single native decision owned by `physicalFamilySourceChecks`, which checks the
source obligations of all eight members. The checker audits the axiom closure
of each declaration.

## Protocol and projection

`Syntax`, `GlobalSyntax`, `StaticProjectability` and `DescriptorImage` define
the protocol language, local operations and compiled protocol data. The
descriptor checkers validate the exact data exported by Rust tests. Their
results apply to those accepted inputs, rather than assuming that every Rust
projection has been proved correct.

`EndpointOwnership` models initial ownership, transfers and source order.
The [ownership harness](../checks/projection/endpoint-delegation/README.md)
executes the production Rust validator and checks its output independently.
`SourceOccurrenceProjection` and `SourceOccurrenceProgress` describe finite
unfoldings in which each send, publication and receive has its own occurrence.
Independent roles and parallel fragments need not advance repetitions together.
For `roll(par(A, B))`, the occurrence model also admits separate finite
unfoldings of the two children when their selected physical participants are
disjoint. Every selected cut checks this separation after delegation binding;
different logical role names do not establish it. `IndependentParallelVisits`
checks the resource-return regression against this rule and retains the
original resource actor and source positions. This does not establish that a
bounded candidate enumerator includes every legal finite prefix.

`GlobalSemantics` and `DistributedProgress` also contain a model with a common
repetition boundary. Results using that boundary have that explicit scope.
The occurrence model is used for asynchronous, pipelined repetition.

`OccurrenceReplay.checkUnfolding` checks
an ordered word against every accepted route path in a supplied finite
unfolding. The caller supplies the observation function. The checker can
therefore hide the iteration number while preserving the phase and message
identity. `checkUnfolding_exact` proves equivalence with an actual
`SourceOccurrenceExecution`. Quantifying over unfoldings gives the exact
finite-word language of that source model. `OccurrenceBounds.finite_plan_bound`
bounds the length of runs using any one fixed expansion.

`CarrierOccurrenceLifting.lift_every_carrier_run` reconstructs an elastic
occurrence history for every finite execution of the FIFO transport model.
It requires a descriptor encoding for accepted wire labels and recovers each
received occurrence from the queue. Applying either result to every deployed
Rust execution still requires a proof that its observed operations, descriptor
images, runtime states and source unfoldings remain related.

## Ownership and transport

`OwnedCallHistory`, `SourceCallHistory` and `DistributedCallExecution` distinguish
transport acceptance from sender publication. Independent sends by one actor
can overlap and publish in a different order from their acceptance.
`DistributedPhysicalExecution` relates those calls to the same FIFO receipts,
ordinary frames, close, abort and local faults.

`OccurrenceResourceOrigin`, `ResourceOccurrenceCausality` and
`OccurrenceResourceCustody` relate that history to the resource authority held
in application values, pending futures or accepted frames. Authority is affine:
at most one usable right exists. A sender's record of an accepted transfer is
not another right to operate the resource.

The theorem
[`a_joint_occurrence_execution_has_retained_resource_authority_and_source_progress`](Hibana/OccurrenceResourceCustody.lean)
combines source progress, FIFO correspondence and retained resource authority
over one qualified execution of an accepted finite unfolding. Its retention
condition excludes retiring the resource needed for the next operation.
The version allowing retirement reports an actual completion or fault boundary.
A transport error alone is not evidence that ownership has been released.

Carrier assumptions include peer and direction binding, FIFO delivery,
nonduplication, replay exclusion, session-run isolation and receive continuity
when the holder changes. Normal close preserves accepted frames until they
are received. Abort and fencing have separate rules. Neither a deadline nor
`Offline` proves non-delivery or authorizes ownership recovery.

`OfferDelegation.commit_after_requeues` connects the ordered carrier's
preview/requeue transitions with affine endpoint receipt. Starting with one
issued binding, a finite sequence of successful preview/requeue pairs on
one channel, with no intervening carrier operation, exposes the same head.
Committing its matching in-flight receipt leaves exactly one usable receiver
view and no residual receipt for that binding. Applying this to arbitrary Rust
`RouteBranch` destructors requires proving their actual receipt disposition
and the provenance of the frame at the implementation boundary.

## Correspondence with Rust

The generated-input checks read real projection data and operation observations
from production tests. They check selection, dependencies, cursor changes,
operation slots, pending sends, ownership and physical receipts against the
models. Accepted observations are evidence for those executions. Completeness
of arbitrary Rust instrumentation and all reachable Rust states is not a theorem
of this package.

The compiled `endpointConformance` executable compares Rust and model decisions
over bounded schedules. Input comes from public `project` and actual Endpoint
operations. It checks both kinds of disagreement, stalled cuts, split transport
acceptance and completion, and close/abort schedules. Mutation controls check
that lost ownership, lost dependencies and unnecessary serialization are detected.
Schedules are JSON input, rather than generated Lean declarations.

Production Rust ownership and borrowing, native tests, Miri and bounded Kani
checks complement these models. The implementation remains responsible for
making a legitimately held Endpoint callable and preserving accepted frames
across holder changes. The model does not assume success of the Rust call that
the implementation is meant to justify.

Participants must invoke the permitted continuation, retain authority-bearing
values and futures until completion or ordinary drop, and drive independent
fragments when required. The executor must poll those futures. These are
application and executor assumptions. A theorem that a model transition exists
is not a theorem that arbitrary Rust code eventually executes it.

## Run and audit

Use the toolchain in [`lean-toolchain`](lean-toolchain). From the repository root:

```sh
TOOLCHAIN=stable bash .github/scripts/lib/resource_guard.sh \
  bash .github/scripts/check_lean_proofs.sh
```

The gate builds the common package serially, checks theorem types and permitted
axioms against [`claims/`](claims), regenerates Rust inputs, and checks them with
the Lean kernel or compiled conformance executable. Missing or extra claims,
failed generators, malformed inputs and forbidden axioms are errors.
The audit separates three kinds of checks:

| Check | Trusted computation |
| --- | --- |
| Common model theorems and generated artifacts audited with `--kernel` | Lean kernel; only `propext` and `Quot.sound` are permitted |
| Finite acceptance certificates and their derived sample claims in `Generated.lean` | `native_decide`, which also trusts Lean's compiler and native runtime |
| JSON schedule comparisons | The compiled Lean oracle, used as an executable test |

`DistributedSemanticsExamples.lean` and `StaticProjectabilityExamples.lean` also
use `native_decide` for finite anonymous regression examples. They export no
named model theorems. Other common model files cannot use `native_decide`.

The Rust [certificate exporter](../../src/test_support/lean_proof_export/projection_certificate.rs)
generates the finite projectability and verified-protocol acceptance checks.
Their consequences for those concrete inputs inherit that native trust. They
must not be described as kernel-only certificates. The
[generated-claim auditor](../../.github/ci-tests/check_generated_lean_axioms.rs)
checks the exact native decision owners and their dependency closure, and
rejects any native dependency in a kernel-only claim. `sorry` and undeclared
axioms are rejected in every category.

The [standalone implementation checks](../checks/README.md) run separately from
this package's inventory. Their dependency output can also include
`Classical.choice`, as in the [lowest-bit proof](../checks/runtime/pending-events/Scan.lean).

Generated input and logs belong to build or temporary directories. They are not
protocol state, and are never used to authorize application operations.
