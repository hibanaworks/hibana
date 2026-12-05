#!/usr/bin/env bash
set -euo pipefail

usage() {
  echo 'usage: check_lean_proofs.sh [--models|--generated|--physical|--production]'
}

case "$#:${1:-}" in
  0:) selection=all ;;
  1:--help|1:-h) usage; exit 0 ;;
  1:--models) selection=models ;;
  1:--generated) selection=generated ;;
  1:--physical) selection=physical ;;
  1:--production) selection=production ;;
  *) usage >&2; exit 2 ;;
esac

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROOF_DIR="${ROOT_DIR}/proofs/lean"
GENERATED="${ROOT_DIR}/target/lean-proof/Generated.lean"
PHYSICAL_GENERATED="${ROOT_DIR}/target/lean-proof/PhysicalProtocolFamilyGenerated.lean"
RUNTIME_GENERATED="${ROOT_DIR}/target/lean-proof/RuntimeGenerated.lean"
PUBLIC_OPERATION_GENERATED="${ROOT_DIR}/target/lean-proof/PublicOperationGenerated.lean"
PUBLIC_OPERATION_CUT_GENERATED="${ROOT_DIR}/target/lean-proof/ParallelOperationCutGenerated.lean"
ELASTIC_CONTINUATION_GENERATED="${ROOT_DIR}/target/lean-proof/ElasticContinuationGenerated.lean"
CONFORMANCE_INPUTS="${ROOT_DIR}/target/lean-proof/EndpointConformanceInputs.lean"
CONFORMANCE_CASES="${ROOT_DIR}/target/lean-proof/EndpointConformanceCases.json"
CONFORMANCE_GENERATED="${ROOT_DIR}/target/lean-proof/EndpointConformanceGenerated.lean"
PHASE_CASES="${ROOT_DIR}/target/lean-proof/EndpointPhaseCases.json"
FAULT_PHASE_CASES="${ROOT_DIR}/target/lean-proof/EndpointFaultPhaseCases.json"
CAUSAL_GENERATED="${ROOT_DIR}/target/lean-proof/CausalGenerated.lean"
PARALLEL_GENERATED="${ROOT_DIR}/target/lean-proof/ParallelGenerated.lean"
PROGRAM_COLUMNS_GENERATED="${ROOT_DIR}/target/lean-proof/ProgramColumnsGenerated.lean"
PARTIAL_CHOICE_GENERATED="${ROOT_DIR}/target/lean-proof/PartialChoiceGenerated.lean"
PEER_WITNESS_GENERATED="${ROOT_DIR}/target/lean-proof/PeerWitnessGenerated.lean"
CONTROLLER_GENERATED="${ROOT_DIR}/target/lean-proof/ControllerGenerated.lean"
INGRESS_GENERATED="${ROOT_DIR}/target/lean-proof/IngressGenerated.lean"
REENTRY_GENERATED="${ROOT_DIR}/target/lean-proof/ReentryGenerated.lean"
OWNED_RECOVERY_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedRecoveryGenerated.lean"
LOCAL_RETURN_GENERATED="${ROOT_DIR}/target/lean-proof/LocalReturnGenerated.lean"
PENDING_BORROW_GENERATED="${ROOT_DIR}/target/lean-proof/PendingBorrowGenerated.lean"
FUTURE_INVENTORY_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedFutureInventoryGenerated.lean"
FUTURE_CUSTODY_GENERATED="${ROOT_DIR}/target/lean-proof/FutureCustodyGenerated.lean"
OWNED_CLOSURE_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedClosureGenerated.lean"
OWNED_ABORT_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedAbortGenerated.lean"
TRANSPORT_SEND_FAULT_GENERATED="${ROOT_DIR}/target/lean-proof/TransportSendFaultGenerated.lean"
TRANSPORT_RECEIVE_FAULT_GENERATED="${ROOT_DIR}/target/lean-proof/TransportReceiveFaultGenerated.lean"
OWNED_DROP_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedDropGenerated.lean"
COMPLETED_RETIREMENT_GENERATED="${ROOT_DIR}/target/lean-proof/CompletedViewRetirementGenerated.lean"
SOURCE_ORDER_GENERATED="${ROOT_DIR}/target/lean-proof/SourceOrderGenerated.lean"
OWNED_ENTRY_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedEntryGenerated.lean"
ACTOR_COMMIT_GENERATED="${ROOT_DIR}/target/lean-proof/ActorCommitGenerated.lean"
ACTOR_ADMISSION_GENERATED="${ROOT_DIR}/target/lean-proof/ActorAdmissionGenerated.lean"
ACTOR_VISIT_GENERATED="${ROOT_DIR}/target/lean-proof/ActorVisitProgressGenerated.lean"
ACTOR_MUTATION_GENERATED="${ROOT_DIR}/target/lean-proof/ActorMutationCoverageGenerated.lean"
SOURCE_INTERVAL_GENERATED="${ROOT_DIR}/target/lean-proof/SourceHandoffIntervalGenerated.lean"
FUTURE_PREDECESSOR_GENERATED="${ROOT_DIR}/target/lean-proof/OwnedFuturePredecessorGenerated.lean"
SEND_COMPLETION_GENERATED="${ROOT_DIR}/target/lean-proof/SendCompletionGenerated.lean"
ACTOR_REENTRY_COMMIT_GENERATED="${ROOT_DIR}/target/lean-proof/ActorReentryCommitGenerated.lean"
ACTOR_PARALLEL_REENTRY_GENERATED="${ROOT_DIR}/target/lean-proof/ActorParallelReentryGenerated.lean"
MIXED_SEND_ADMISSION_GENERATED="${ROOT_DIR}/target/lean-proof/MixedSendAdmissionGenerated.lean"
DISTRIBUTED_SOURCE_GENERATED="${ROOT_DIR}/target/lean-proof/DistributedSourceGenerated.lean"
ASYNC_SOURCE_GENERATED="${ROOT_DIR}/target/lean-proof/AsyncSourcePublicationGenerated.lean"
ASYNC_OPERATION_CUT_GENERATED="${ROOT_DIR}/target/lean-proof/AsyncOperationCutGenerated.lean"
DISTRIBUTED_CHOICE_GENERATED="${ROOT_DIR}/target/lean-proof/DistributedChoiceGenerated.lean"
FRAME_DOMAINS_GENERATED="${ROOT_DIR}/target/lean-proof/FrameDomainsGenerated.lean"
LOGICAL_VIEW_WORD_GENERATED="${ROOT_DIR}/target/lean-proof/LogicalViewWordGenerated.lean"
OCCURRENCE_CHOICE_GENERATED="${ROOT_DIR}/target/lean-proof/OccurrenceChoiceGenerated.lean"
RECEIPT_REFRESH_GENERATED="${ROOT_DIR}/target/lean-proof/ReceiptRefreshGenerated.lean"
ACTOR_ROUTE_LEFT_REENTRY_GENERATED="${ROOT_DIR}/target/lean-proof/ActorRouteLeftReentryGenerated.lean"
ACTOR_ROUTE_RIGHT_REENTRY_GENERATED="${ROOT_DIR}/target/lean-proof/ActorRouteRightReentryGenerated.lean"
GENERATED_CLAIM_SNAPSHOT="${PROOF_DIR}/claims/qualified-generated-claim-surface.txt"
RUNTIME_CLAIM_SNAPSHOT="${PROOF_DIR}/claims/runtime-generated-claim-surface.txt"
PUBLIC_OPERATION_CLAIM_SNAPSHOT="${PROOF_DIR}/claims/public-operation-generated-claim-surface.txt"
STATIC_CLAIM_SNAPSHOT="${PROOF_DIR}/claims/all-claim-surface.txt"
EXAMPLE_CLAIM_SNAPSHOT="${PROOF_DIR}/claims/example-claim-surface.txt"
TOOLCHAIN="${TOOLCHAIN:-stable}"

# Preserve the auditor's failure evidence even when the caller captures stdout.
run_audit() {
  local audit_output audit_status
  if audit_output="$(bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" "$@")"; then
    printf '%s\n' "${audit_output}"
  else
    audit_status=$?
    printf '%s\n' "${audit_output}" >&2
    return "${audit_status}"
  fi
}

check_qualified_family() {
  local lean_output
  lean_output="$(run_audit generated-axioms --qualified \
    "${GENERATED}" "${PROOF_DIR}" "${GENERATED_CLAIM_SNAPSHOT}")"
  printf '%s\n' "${lean_output}"
  printf '%s\n' "${lean_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers generated
}

generate_and_check_production_family() (
  local exporter=global::event_program_cursor_tests::lean_proof_export::export_production_trace_for_lean
  if [[ "$selection" == physical || "$selection" == production ]]; then
    hibana_disable_repo_tests_cfg
    export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }--cfg hibana_generated_protocols"
    export HIBANA_GENERATED_PROTOCOL_SHAPES="${ROOT_DIR}/tests/support/lean_proofs.rs"
    exporter=endpoint::generated_protocol_shapes::cursor::lean_proof_export::export_production_trace_for_lean
  fi
  mkdir -p "$(dirname "${PHYSICAL_GENERATED}")"
  : > "${PHYSICAL_GENERATED}"
  : > "${GENERATED}"
  CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
    "${exporter}" -- --ignored --exact
  if [[ "$selection" == production ]]; then
    check_qualified_family
    return
  fi
  run_audit generated-axioms --physical "${PHYSICAL_GENERATED}" "${PROOF_DIR}" \
    "${PROOF_DIR}/claims/physical-protocol-family-generated-claim-surface.txt" 21
)

bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard toolchain "${PROOF_DIR}"
bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" build-serial "${PROOF_DIR}"
if [[ "$selection" == physical || "$selection" == production ]]; then
  source "${ROOT_DIR}/.github/scripts/repo_rustflags.sh"
  generate_and_check_production_family
  exit 0
fi
if [[ "$selection" != generated ]]; then
lean_binary="$(ELAN_TOOLCHAIN="$(cat "$PROOF_DIR/lean-toolchain")" elan which lean)"
LEAN_BIN="$lean_binary" bash "${ROOT_DIR}/.github/scripts/lib/supplemental_proofs_tool.sh" module-self-test

bash "${ROOT_DIR}/.github/scripts/check_lean_claim_surface.sh"
static_audit_output="$(run_audit \
  theorem-inventory \
  --static "${PROOF_DIR}" "${STATIC_CLAIM_SNAPSHOT}" 1376 842 386 148)"
printf '%s\n' "${static_audit_output}"
printf '%s\n' "${static_audit_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers static
bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" theorem-inventory \
  --example-types "${PROOF_DIR}" "${EXAMPLE_CLAIM_SNAPSHOT}" 35

LEAN_PATH="${PROOF_DIR}/.lake/build/lib/lean" \
  bash "${ROOT_DIR}/.github/scripts/check_implementation_proofs.sh"
fi

if [[ "$selection" == models ]]; then
  echo 'Lean model definitions, theorem types and axiom boundaries passed'
  exit 0
fi

source "${ROOT_DIR}/.github/scripts/repo_rustflags.sh"
hibana_enable_repo_tests_cfg
mkdir -p "$(dirname "${GENERATED}")"
# Regenerate real Endpoint outcomes, then execute the independent source
# projection/FIFO oracle. These are bounded model comparisons, not proofs or
# source-string checks. Empty output prevents stale data from passing if a
# test filter ever stops matching.
: > "${CONFORMANCE_CASES}"
: > "${CONFORMANCE_INPUTS}"
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::bounded_conformance::bounded_public_schedules_emit_executable_lean_conformance_cases \
  -- --exact --nocapture
# Keep physical acceptance separate from sender completion. The first loan,
# independent tick, return and next loan enumerate all enabled I/O releases;
# the owned/par/roll localsides run as concurrent hibana-runtime scopes.
: > "${PHASE_CASES}"
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::bounded_conformance::phases::bounded_acceptance_and_completion_schedules_emit_lean_cases \
  -- --exact --nocapture
: > "${FAULT_PHASE_CASES}"
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::bounded_conformance::phases::faults::bounded_close_and_abort_schedules_emit_lean_cases \
  -- --exact --nocapture
# Compile the same independent Lean oracle once. Only small source/image inputs
# enter elaboration; all observed schedules are parsed from JSON at execution.
cat "${ROOT_DIR}/.github/ci-tests/endpoint_conformance.lean" \
  "${ROOT_DIR}/.github/ci-tests/endpoint_phases.lean" \
  "${ROOT_DIR}/.github/ci-tests/endpoint_fault_phases.lean" "${CONFORMANCE_INPUTS}" \
  "${ROOT_DIR}/.github/ci-tests/endpoint_conformance_main.lean" > "${CONFORMANCE_GENERATED}"
# Build imported native objects serially too; Lake's final executable link then
# has no uncached independent import compilations to start concurrently.
bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" build-serial "${PROOF_DIR}" \
  --native Hibana.SourceOccurrenceTrace
(cd "${PROOF_DIR}" && lake build endpointConformance)
"${PROOF_DIR}/.lake/build/bin/endpoint-conformance" completed "${CONFORMANCE_CASES}"
# The combined mode validates the normal source-derived prefix inventory too.
"${PROOF_DIR}/.lake/build/bin/endpoint-conformance" fault-phased "${PHASE_CASES}" "${FAULT_PHASE_CASES}"
rm -f "${GENERATED}" "${RUNTIME_GENERATED}" "${PUBLIC_OPERATION_GENERATED}" "${CAUSAL_GENERATED}" "${PARALLEL_GENERATED}" "${PROGRAM_COLUMNS_GENERATED}" "${PARTIAL_CHOICE_GENERATED}" "${CONTROLLER_GENERATED}" "${INGRESS_GENERATED}" "${REENTRY_GENERATED}" "${ACTOR_COMMIT_GENERATED}" "${ACTOR_REENTRY_COMMIT_GENERATED}" "${ACTOR_PARALLEL_REENTRY_GENERATED}" "${ACTOR_ROUTE_LEFT_REENTRY_GENERATED}" "${ACTOR_ROUTE_RIGHT_REENTRY_GENERATED}"
rm -f "${OWNED_RECOVERY_GENERATED}"
rm -f "${PUBLIC_OPERATION_CUT_GENERATED}"
rm -f "${ELASTIC_CONTINUATION_GENERATED}"
rm -f "${ACTOR_ADMISSION_GENERATED}"
rm -f "${ACTOR_VISIT_GENERATED}"
rm -f "${ACTOR_MUTATION_GENERATED}"
rm -f "${SOURCE_INTERVAL_GENERATED}"
rm -f "${FUTURE_PREDECESSOR_GENERATED}"
rm -f "${SEND_COMPLETION_GENERATED}"
rm -f "${RECEIPT_REFRESH_GENERATED}"
rm -f "${MIXED_SEND_ADMISSION_GENERATED}"
rm -f "${DISTRIBUTED_SOURCE_GENERATED}"
rm -f "${ASYNC_SOURCE_GENERATED}"
rm -f "${ASYNC_OPERATION_CUT_GENERATED}"
rm -f "${DISTRIBUTED_CHOICE_GENERATED}"
rm -f "${FRAME_DOMAINS_GENERATED}"
rm -f "${OCCURRENCE_CHOICE_GENERATED}"
rm -f "${LOCAL_RETURN_GENERATED}"
rm -f "${PENDING_BORROW_GENERATED}"
rm -f "${FUTURE_INVENTORY_GENERATED}"
rm -f "${FUTURE_CUSTODY_GENERATED}"
rm -f "${OWNED_CLOSURE_GENERATED}"
rm -f "${OWNED_ABORT_GENERATED}"
: > "${TRANSPORT_SEND_FAULT_GENERATED}"
: > "${TRANSPORT_RECEIVE_FAULT_GENERATED}"
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::transport_fault:: -- --nocapture
run_audit generated-axioms --kernel "${TRANSPORT_SEND_FAULT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/transport-send-fault-generated-claim-surface.txt" 8
run_audit generated-axioms --kernel "${TRANSPORT_RECEIVE_FAULT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/transport-receive-fault-generated-claim-surface.txt" 8
rm -f "${OWNED_DROP_GENERATED}" "${COMPLETED_RETIREMENT_GENERATED}"
rm -f "${SOURCE_ORDER_GENERATED}"
rm -f "${OWNED_ENTRY_GENERATED}"
rm -f "${PEER_WITNESS_GENERATED}"
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::frame_domains::actual_rolled_frame_identity_keeps_each_source_site_distinct \
  -- --exact
run_audit generated-axioms --kernel "${FRAME_DOMAINS_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/frame-domains-generated-claim-surface.txt" 18
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::admission::source_ready_rows_match_actual_admission_across_a_parallel_owned_visit \
  -- --exact
run_audit generated-axioms --kernel "${ACTOR_ADMISSION_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-admission-generated-claim-surface.txt" 54
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::mutation_coverage::actual_reset_and_recommit_cannot_disappear_between_equal_snapshots \
  -- --exact
run_audit generated-axioms --kernel "${ACTOR_MUTATION_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-mutation-generated-claim-surface.txt" 11
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::handoff_interval::a_last_receipt_keeps_past_and_future_handoffs_outside_pending_parallel_work \
  -- --exact
run_audit generated-axioms --kernel "${SOURCE_INTERVAL_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/source-interval-generated-claim-surface.txt" 19
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::receipt_refresh::a_reentered_earlier_body_refreshes_the_value_after_a_later_source_receipt \
  -- --exact
run_audit generated-axioms --kernel "${RECEIPT_REFRESH_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/receipt-refresh-generated-claim-surface.txt" 36
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::send_wait::an_owned_send_rejects_a_predecessor_that_needs_its_payload_view \
  -- --exact
run_audit generated-axioms --kernel "${FUTURE_PREDECESSOR_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-future-predecessor-generated-claim-surface.txt" 4
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::visit_progress::a_complete_actor_visit_exposes_real_parallel_admissions_and_completion \
  -- --exact
run_audit generated-axioms --kernel "${ACTOR_VISIT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-visit-generated-claim-surface.txt" 24
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  endpoint::kernel::core::commit_delta::send_completion::a_prepared_send_publishes_before_returning_success \
  -- --exact
run_audit generated-axioms --kernel "${SEND_COMPLETION_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/send-completion-generated-claim-surface.txt" 7
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::source_order::source_order_rejects_a_missing_join_and_spurious_parallel_order \
  -- --exact
run_audit generated-axioms --kernel "${SOURCE_ORDER_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/source-order-generated-claim-surface.txt" 8
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::entry_image::missing_wrong_owner_and_unrelated_roll_entry_resources_are_rejected \
  -- --exact
run_audit generated-axioms --kernel "${OWNED_ENTRY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-entry-generated-claim-surface.txt" 5
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::recovery_image::missing_wrong_and_out_of_bounds_owned_receipts_are_rejected \
  -- --exact
run_audit generated-axioms --kernel "${OWNED_RECOVERY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-recovery-generated-claim-surface.txt" 5
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::elastic_continuation::a_queued_old_branch_does_not_skip_the_fresh_body_receive \
  -- --exact
run_audit generated-axioms --kernel "${ELASTIC_CONTINUATION_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/elastic-continuation-generated-claim-surface.txt" 14
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::local_return::a_local_branch_waits_for_another_view_to_receive_its_entry_resource \
  -- --exact
run_audit generated-axioms --kernel "${LOCAL_RETURN_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/local-return-generated-claim-surface.txt" 12
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::pending_reentry::a_pending_owned_send_keeps_its_payload_unavailable_for_resource_dependent_reentry \
  -- --exact
run_audit generated-axioms --kernel "${PENDING_BORROW_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/pending-borrow-generated-claim-surface.txt" 11
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::pending_reentry::an_unpolled_owned_send_cannot_wait_on_its_payload_after_another_view_restarts \
  -- --exact
run_audit generated-axioms --kernel "${FUTURE_INVENTORY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/future-inventory-generated-claim-surface.txt" 4
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::owned::dropping_a_completed_owned_send_does_not_retire_the_returned_resource_view \
  -- --exact
run_audit generated-axioms --kernel "${FUTURE_CUSTODY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/future-custody-generated-claim-surface.txt" 78
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::closure::an_accepted_loan_drains_before_eof_and_its_returned_value_remains_usable \
  -- --exact
run_audit generated-axioms --kernel "${OWNED_CLOSURE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-closure-generated-claim-surface.txt" 7
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::closure::abort::an_aborted_accepted_loan_is_fenced_without_a_receipt_or_reissued_authority \
  -- --exact
run_audit generated-axioms --kernel "${OWNED_ABORT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-abort-generated-claim-surface.txt" 6
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib -- \
  g::role_projection::tests::send_wait::dropping_an_owned_send_cancels_the_run_before_or_during_preparation \
  g::role_projection::tests::retirement::a_completed_view_retires_without_cancelling_independent_work --exact
run_audit generated-axioms --kernel "${OWNED_DROP_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/owned-drop-generated-claim-surface.txt" 120
run_audit generated-axioms --kernel "${COMPLETED_RETIREMENT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/completed-retirement-generated-claim-surface.txt" 29
generate_and_check_production_family
CARGO_BUILD_JOBS=1 \
  RUST_TEST_THREADS=1 \
  cargo +"${TOOLCHAIN}" test -p hibana --lib \
    rendezvous::core::storage_layout::capacity::tests::formal_certificate_export::export_runtime_certificates_for_lean \
    -- --ignored --exact
CARGO_BUILD_JOBS=1 \
  RUST_TEST_THREADS=1 \
  cargo +"${TOOLCHAIN}" test -p hibana --lib \
    endpoint::kernel::core::public_operation::tests::export_public_operation_kernel_for_lean \
    -- --ignored --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  endpoint::parallel::tests::parallel_arms_poll_independently_and_join_the_same_parent \
  -- --exact
run_audit generated-axioms --kernel "${PUBLIC_OPERATION_CUT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/parallel-operation-cut-generated-claim-surface.txt" 15
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  global::const_dsl::receive_lane_causality::tests::export_causal_flow_for_lean \
  -- --ignored --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  global::event_program_cursor_tests::lean_proof_export::parallel_certificate::export_parallel_dependencies_for_lean \
  -- --ignored --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::program_columns::export_program_columns_for_lean \
  -- --ignored --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::commit::owned_commits_publish_the_shared_actor_step_and_resource_view_together \
  -- --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::reentry_choice::an_enclosing_choice_survives_two_delegated_roll_visits \
  -- --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::reentry_parallel::parallel_loan_reentry_preserves_the_other_body_and_completed_tail \
  -- --exact
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::mixed_send_admission::ordinary_and_owned_acceptances_keep_the_same_fifo_through_reentry \
  -- --exact
run_audit generated-axioms --kernel "${MIXED_SEND_ADMISSION_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/mixed-send-admission-generated-claim-surface.txt" 22
run_audit generated-axioms --kernel "${DISTRIBUTED_SOURCE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/distributed-source-generated-claim-surface.txt" 28
if [[ "$(uname -s)" == Linux ]]; then
  (
    hibana_disable_repo_tests_cfg
    export RUSTFLAGS="${RUSTFLAGS:+${RUSTFLAGS} }--cfg hibana_generated_protocols"
    export HIBANA_GENERATED_PROTOCOL_SHAPES="${ROOT_DIR}/tests/support/linux_preemption_proof.rs"
    CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
      endpoint::generated_protocol_shapes::preemption::a_tcp_receiver_returns_the_resource_while_the_send_is_pending_between_polls \
      -- --exact
  )
else
  CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
    g::role_projection::tests::native::network::preemption::a_tcp_receiver_returns_the_resource_while_the_send_is_pending_between_polls \
    -- --exact
fi
run_audit generated-axioms --kernel "${ASYNC_SOURCE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/async-source-generated-claim-surface.txt" 9
run_audit generated-axioms --kernel "${ASYNC_OPERATION_CUT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/async-operation-cut-generated-claim-surface.txt" 6
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::occurrence_choice::changing_rolled_loans_teach_only_the_received_occurrences_choices \
  -- --exact
run_audit generated-axioms --kernel "${OCCURRENCE_CHOICE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/occurrence-choice-generated-claim-surface.txt" 51
run_audit generated-axioms --kernel "${DISTRIBUTED_CHOICE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/distributed-choice-generated-claim-surface.txt" 14
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::logical_view_word::a_logical_wire_word_keeps_its_order_when_the_sender_changes_holder \
  -- --exact
run_audit generated-axioms --kernel "${LOGICAL_VIEW_WORD_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/logical-view-word-generated-claim-surface.txt" 27
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib \
  g::role_projection::tests::partial_choice::a_service_uses_the_delegated_peer_without_knowing_its_physical_holder \
  -- --exact
run_audit generated-axioms --kernel "${PEER_WITNESS_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/peer-witness-generated-claim-surface.txt" 19
CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 cargo +"${TOOLCHAIN}" test -p hibana --lib -- \
  g::role_projection::tests::conditional_controller::remote_controller::a_conditional_controller_does_not_take_authority_from_its_co_resident_observer \
  g::role_projection::tests::conditional_controller::co_resident_controller::a_conditional_controller_does_not_take_authority_from_its_co_resident_observer \
  --exact
run_audit generated-axioms --kernel "${ACTOR_ROUTE_LEFT_REENTRY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-route-left-reentry-generated-claim-surface.txt" 82
run_audit generated-axioms --kernel "${ACTOR_ROUTE_RIGHT_REENTRY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-route-right-reentry-generated-claim-surface.txt" 86
run_audit generated-axioms --kernel "${ACTOR_REENTRY_COMMIT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-reentry-commit-generated-claim-surface.txt" 36
run_audit generated-axioms --kernel "${ACTOR_PARALLEL_REENTRY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-parallel-reentry-generated-claim-surface.txt" 44
run_audit generated-axioms --kernel "${ACTOR_COMMIT_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/actor-commit-generated-claim-surface.txt" 69
run_audit generated-axioms --kernel "${PROGRAM_COLUMNS_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/program-columns-generated-claim-surface.txt" 139
run_audit generated-axioms --kernel "${PARTIAL_CHOICE_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/partial-choice-generated-claim-surface.txt" 30
run_audit generated-axioms --kernel "${CONTROLLER_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/controller-generated-claim-surface.txt" 57
run_audit generated-axioms --kernel "${INGRESS_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/ingress-generated-claim-surface.txt" 16
run_audit generated-axioms --kernel "${REENTRY_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/reentry-generated-claim-surface.txt" 97
parallel_output="$(run_audit generated-axioms \
  --kernel "${PARALLEL_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/parallel-generated-claim-surface.txt" 176)"
printf '%s\n' "${parallel_output}"
printf '%s\n' "${parallel_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers parallel
causal_output="$(run_audit generated-axioms \
  --kernel "${CAUSAL_GENERATED}" "${PROOF_DIR}" \
  "${PROOF_DIR}/claims/causal-generated-claim-surface.txt" 36)"
printf '%s\n' "${causal_output}"
printf '%s\n' "${causal_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers causal
check_qualified_family
runtime_lean_output="$(run_audit generated-axioms \
  --kernel "${RUNTIME_GENERATED}" "${PROOF_DIR}" "${RUNTIME_CLAIM_SNAPSHOT}" 16)"
printf '%s\n' "${runtime_lean_output}"
printf '%s\n' "${runtime_lean_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers runtime
public_operation_lean_output="$(run_audit \
  generated-axioms \
  --kernel "${PUBLIC_OPERATION_GENERATED}" "${PROOF_DIR}" \
  "${PUBLIC_OPERATION_CLAIM_SNAPSHOT}" 2)"
printf '%s\n' "${public_operation_lean_output}"
printf '%s\n' "${public_operation_lean_output}" | bash "${ROOT_DIR}/.github/scripts/lib/lean_audit_tool.sh" proof-guard markers public-operation

echo "Lean proof gate passed"
