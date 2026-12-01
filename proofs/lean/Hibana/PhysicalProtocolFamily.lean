import Hibana.Deployment

namespace Hibana

/-- An accepted cursor operation already binds its action to the graph at the
same ordinal. The matching source-channel premise remains explicit. -/
theorem admitted_cursor_sends_refine_the_matching_elastic_history (d : ExactDescriptorCertificate) :
    ExactDescriptorPipelinedSendRefinement d := by
  intro cursor nextCursor event history globalId peer label schema atEvent projected channel wf step
  obtain ⟨op, opAt, opId, admitted⟩ := descriptor_cursor_step_simulates_admission step
  obtain ⟨localEvent, _, localAt, _, action, _⟩ := admission_acceptance_is_exact_commit admitted
  change (projectGraph d.image.role d.choreo).events[op.eventId]? = some localEvent at localAt
  change localEvent.action = op.action at action
  rw [opId] at localAt
  have atAction :
      ((projectGraph d.image.role d.choreo).events.map Event.action)[d.choreo.localEventId d.image.role globalId]? =
        some op.action := by
    rw [List.getElem?_map, localAt]
    simp [action]
  have same := Option.some.inj (atAction.symm.trans (project_graph_action_at_global_event_local_id atEvent projected))
  have columns := decoded_event_operation_binds_exact_columns opAt
  exact ⟨by simpa [same] using columns.2.1, elastic_admission_preserves_well_formed wf globalId,
    rfl, rfl, rfl, channel⟩

/-- The physical branch retains the logical projectability/causal certificates.
Every role descriptor must agree with the source-derived physical columns. -/
def VerifiedProtocolCertificate.PhysicalAllRolesRefine
    (c : VerifiedProtocolCertificate) (s n : Nat) (ch : Choreo) : Prop :=
  c.projectability.Projectable s n ch ∧
  c.distributedProgress.check s n ch = true ∧ c.descriptors.length = n ∧
  ∀ (i : Nat) (d : ExactDescriptorCertificate), c.descriptors[i]? = some d →
    d.physicalFastDomain = true ∧ d.PhysicalRefines ∧ d.choreo = ch ∧ d.image.role = i ∧ ExactDescriptorPipelinedSendRefinement d ∧ d.image.PlainRollHandoffsExact

private theorem physicalDescriptorsAt (ch : Choreo) (start : Nat) (ds : List ExactDescriptorCertificate)
    (good : checkPhysicalDescriptorCertificates ch start ds = true) :
    ∀ i d, ds[i]? = some d →
      d.physicalFastCheck = true ∧ d.choreo = ch ∧ d.image.role = start + i := by
  induction ds generalizing start with
  | nil => simp
  | cons head tail ih =>
    simp only [checkPhysicalDescriptorCertificates, Bool.and_eq_true, decide_eq_true_eq] at good
    rcases good with ⟨⟨⟨ok, choreo⟩, role⟩, rest⟩
    intro i d atD
    cases i with
    | zero =>
      simp only [List.getElem?_cons_zero, Option.some.injEq] at atD
      subst d
      exact ⟨ok, choreo, by simpa using role⟩
    | succ i =>
      have later := ih (start+1) rest i d (by simpa using atD)
      exact ⟨later.1, later.2.1, by omega⟩

theorem physical_verified_protocol_all_roles {c : VerifiedProtocolCertificate}
    (ok : c.physicalFastCheck s n ch = true) : c.PhysicalAllRolesRefine s n ch := by
  simp only [VerifiedProtocolCertificate.physicalFastCheck, Bool.and_eq_true, decide_eq_true_eq] at ok
  obtain ⟨p, d, count, roles⟩ := ok
  refine ⟨projectability_certificate_sound p, d, count, ?_⟩
  intro i descriptor present
  have good := physicalDescriptorsAt ch 0 c.descriptors roles i descriptor present
  obtain ⟨scope, matched⟩ := physical_fast_certificate_sound good.1
  exact ⟨scope, matched, good.2.1, by simpa using good.2.2,
    admitted_cursor_sends_refine_the_matching_elastic_history descriptor,
    physical_fast_certificate_handoffs_sound good.1⟩

inductive DescriptorProjectionMode where
  | structural
  | physicalFast
  deriving Repr, BEq, DecidableEq

/-- The family records a mode for each protocol. The two modes have distinct
byte interpretations and distinct result types. -/
structure ProtocolProjectionMember where
  mode : DescriptorProjectionMode
  session : Nat
  roleCount : Nat
  choreo : Choreo
  certificate : VerifiedProtocolCertificate

def ProtocolProjectionMember.sourceCheck (m : ProtocolProjectionMember) : Bool :=
  m.certificate.projectability.check m.session m.roleCount m.choreo &&
    m.certificate.distributedProgress.check m.session m.roleCount m.choreo

theorem source_checked_projection_member_has_logical_progress (m : ProtocolProjectionMember)
    (src : m.sourceCheck = true) :
    GlobalSemanticallyUnstuck m.session m.roleCount m.choreo ∧
    DistributedSemanticallyUnstuck m.session m.roleCount m.choreo := by
  obtain ⟨projected, distributed⟩ := Bool.and_eq_true_iff.mp src
  unfold ProjectabilityCertificate.check at projected
  exact ⟨projectability_certificate_establishes_semantic_unstuckness
    (Bool.and_eq_true_iff.mp projected).1,
    distributed_progress_certificate_establishes_unstuckness distributed⟩

def ProtocolProjectionMember.descriptorCheck (m : ProtocolProjectionMember) : Bool :=
  decide (m.certificate.descriptors.length = m.roleCount) &&
    match m.mode with
    | .structural => checkDescriptorCertificates m.choreo 0 m.certificate.descriptors
    | .physicalFast => checkPhysicalDescriptorCertificates m.choreo 0 m.certificate.descriptors

def ProtocolProjectionMember.Guarantees (m : ProtocolProjectionMember) : Prop :=
  match m.mode with
  | .structural => ProtocolExecutionGuarantees m.certificate m.session m.roleCount m.choreo
  | .physicalFast => m.certificate.PhysicalAllRolesRefine m.session m.roleCount m.choreo

theorem a_checked_projection_member_has_its_qualified_guarantees (m : ProtocolProjectionMember)
    (src : m.sourceCheck = true) (desc : m.descriptorCheck = true) : m.Guarantees := by
  rcases m with ⟨mode,s,n,ch,c⟩
  cases mode with
  | structural =>
    apply verified_protocol_establishes_execution_guarantees
    simpa [VerifiedProtocolCertificate.check, ProtocolProjectionMember.sourceCheck,
      ProtocolProjectionMember.descriptorCheck, Bool.and_assoc] using
      (Bool.and_eq_true_iff.mpr ⟨src,desc⟩)
  | physicalFast =>
    apply physical_verified_protocol_all_roles
    simpa [VerifiedProtocolCertificate.physicalFastCheck, ProtocolProjectionMember.sourceCheck,
      ProtocolProjectionMember.descriptorCheck, Bool.and_assoc] using
      (Bool.and_eq_true_iff.mpr ⟨src,desc⟩)

def ProjectionFamilyRefines (family : List ProtocolProjectionMember) : Prop :=
  ∀ m ∈ family, m.Guarantees

theorem a_checked_projection_family_refines
    (sources : family.all ProtocolProjectionMember.sourceCheck = true)
    (descriptors : family.all ProtocolProjectionMember.descriptorCheck = true) :
    ProjectionFamilyRefines family := by
  intro m atM
  exact a_checked_projection_member_has_its_qualified_guarantees m
    (List.all_eq_true.mp sources m atM) (List.all_eq_true.mp descriptors m atM)

def checkProjectionDeployments : List ProtocolProjectionMember → List StaticDeploymentEntry → Bool
  | [], [] => true
  | m :: ms, e :: es => checkRoleImages m.certificate e.roleImages && checkProjectionDeployments ms es
  | _, _ => false

inductive ProjectionDeploymentsExact : List ProtocolProjectionMember → List StaticDeploymentEntry → Prop where
  | nil : ProjectionDeploymentsExact [] []
  | cons : RoleImagesExact m.certificate e.roleImages →
      ProjectionDeploymentsExact ms es → ProjectionDeploymentsExact (m :: ms) (e :: es)

theorem checked_projection_deployments_are_exact
    (members : List ProtocolProjectionMember) (entries : List StaticDeploymentEntry)
    (ok : checkProjectionDeployments members entries = true) :
    ProjectionDeploymentsExact members entries := by
  induction members generalizing entries with
  | nil =>
    cases entries with
    | nil => exact .nil
    | cons => simp [checkProjectionDeployments] at ok
  | cons m ms ih =>
    cases entries with
    | nil => simp [checkProjectionDeployments] at ok
    | cons e es =>
      obtain ⟨first,rest⟩ := Bool.and_eq_true_iff.mp ok
      exact .cons (role_images_checker_sound first) (ih es rest)

end Hibana
