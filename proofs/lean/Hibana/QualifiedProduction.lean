import Hibana.ProductionEndToEnd
import Hibana.PhysicalProtocolFamily

namespace Hibana

/-- A deployment can carry both structural and source-qualified physical
certificates. The tag determines which refinement is required of each member. -/
structure VerifiedProjectionMember where
  projection : ProtocolProjectionMember
  accepted : projection.Guarantees
  codecs : List VerifiedCodec
  codecCoverage : VerifiedCodecCoverage projection.choreo codecs

def VerifiedProtocolMember.asStructural (m : VerifiedProtocolMember) : VerifiedProjectionMember :=
  { projection := ⟨.structural,m.session,m.roleCount,m.choreo,m.certificate⟩
    accepted := verified_protocol_family_member_has_execution_guarantees m
    codecs := m.codecs
    codecCoverage := m.codecCoverage }

def VerifiedProjectionMember.fromPhysical (s n : Nat) (ch : Choreo) (c : VerifiedProtocolCertificate)
    (accepted : c.physicalFastCheck s n ch = true) (codecs : List VerifiedCodec)
    (coverage : VerifiedCodecCoverage ch codecs) : VerifiedProjectionMember :=
  { projection := ⟨.physicalFast,s,n,ch,c⟩
    accepted := physical_verified_protocol_all_roles accepted
    codecs
    codecCoverage := coverage }

def checkProjectionFamilyCapabilities (family : List VerifiedProjectionMember) : Bool :=
  requiredProtocolCapabilities.all fun k => family.any fun m => m.projection.choreo.hasCapability k

def ProjectionFamilyCapabilityCoverage (family : List VerifiedProjectionMember) : Prop :=
  ∀ k ∈ requiredProtocolCapabilities, ∃ m ∈ family, m.projection.choreo.hasCapability k = true

theorem checked_projection_family_covers_capabilities {family : List VerifiedProjectionMember}
    (ok : checkProjectionFamilyCapabilities family = true) : ProjectionFamilyCapabilityCoverage family := by
  intro k hk
  exact List.any_eq_true.mp (List.all_eq_true.mp ok k hk)

/-- The primary keeps the original cross-tool owner, prepared kernel and carrier
requirements. Every family member carries its own branch-specific protocol and
codec guarantees. All role images are checked in their original order. -/
structure AssumptionIndexedProjectionProductionRefinement
    (OwnerVerified : ProductionKernelOwner → PreparedKernelSemantics → Prop)
    (profile : CarrierProfile) (Fairness : Prop) (primary : VerifiedProtocolMember)
    (family : List VerifiedProjectionMember) (deployment : DeploymentEvidence)
    (kernelArtifact : ProductionKernelArtifact) (kernel : PreparedKernelSemantics)
    (entries : List StaticDeploymentEntry) : Prop where
  primaryInFamily : primary.asStructural ∈ family
  familyCapabilities : ProjectionFamilyCapabilityCoverage family
  staticDeployment : ProjectionDeploymentsExact (family.map (·.projection)) entries
  codecRegistryExact : deployment.codecs = primary.codecs
  kernelEvidence : CrossToolProductionRefinement OwnerVerified kernelArtifact kernel
    primary.session primary.roleCount primary.choreo
  endToEnd : AssumptionIndexedEndToEndRefinement profile Fairness
    primary.certificate primary.session primary.roleCount primary.choreo deployment kernel

theorem assumption_indexed_qualified_production_refinement
    {OwnerVerified : ProductionKernelOwner → PreparedKernelSemantics → Prop}
    {profile : CarrierProfile} {Fairness : Prop} {primary : VerifiedProtocolMember}
    {family : List VerifiedProjectionMember} {deployment : DeploymentEvidence}
    {artifact : ProductionKernelArtifact} {kernel : PreparedKernelSemantics}
    {entries : List StaticDeploymentEntry}
    (primaryMember : primary.asStructural ∈ family)
    (capabilities : ProjectionFamilyCapabilityCoverage family)
    (installed : ProjectionDeploymentsExact (family.map (·.projection)) entries)
    (images : checkRoleImages primary.certificate deployment.roleImages = true)
    (codecs : deployment.codecs = primary.codecs)
    (checked : artifact.check primary.session primary.roleCount primary.choreo = true)
    (refinement : PreparedKernelRefinement kernel primary.session primary.roleCount primary.choreo)
    (owners : ProductionOwnerEvidence OwnerVerified artifact kernel)
    (carrier : profile.Holds deployment.carrier deployment.abstraction Fairness) :
    AssumptionIndexedProjectionProductionRefinement OwnerVerified profile Fairness primary family
      deployment artifact kernel entries := by
  have coverage : VerifiedCodecCoverage primary.choreo deployment.codecs := by
    rw [codecs]
    exact primary.codecCoverage
  exact ⟨primaryMember, capabilities, installed, codecs,
    accepted_production_kernel_artifact_combines_with_external_kernel_refinement checked refinement owners,
    assumption_indexed_epoch_erased_byte_exact_end_to_end_refinement primary.accepted images coverage refinement carrier⟩

end Hibana
