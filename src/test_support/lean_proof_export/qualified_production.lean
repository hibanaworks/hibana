-- replace generatedCyclicRollProjectionRole{role}ExactAccepted
theorem generatedCyclicRollProjectionRole{role}SignedProjection :
    generatedCyclicRollProjectionRole{role}Exact.check = false ∧
    generatedCyclicRollProjectionRole{role}Exact.physicalFastCheck = true := by
  decide

-- replace generatedCyclicRollProjectionRole{role}ExactRefines
theorem generatedCyclicRollProjectionRole{role}PhysicalRefines :
    generatedCyclicRollProjectionRole{role}Exact.physicalFastDomain = true ∧
    generatedCyclicRollProjectionRole{role}Exact.PhysicalRefines ∧
    generatedCyclicRollProjectionRole{role}Exact.image.PlainRollHandoffsExact := by
  obtain ⟨domain, matched⟩ := Hibana.physical_fast_certificate_sound
    generatedCyclicRollProjectionRole{role}SignedProjection.2
  exact ⟨domain,matched,Hibana.physical_fast_certificate_handoffs_sound
    generatedCyclicRollProjectionRole{role}SignedProjection.2⟩

-- replace generatedCyclicRollVerifiedProtocolAccepted
theorem generatedCyclicRollSignedProtocol :
    generatedCyclicRollVerifiedProtocol.check 0 3 generatedCyclicRollChoreo = false ∧
    generatedCyclicRollVerifiedProtocol.physicalFastCheck 0 3 generatedCyclicRollChoreo = true := by
  constructor
  · have mismatch : Hibana.checkDescriptorCertificates generatedCyclicRollChoreo 0
        generatedCyclicRollVerifiedProtocol.descriptors = false := by decide
    simp [Hibana.VerifiedProtocolCertificate.check,mismatch]
  · native_decide

-- replace generatedCyclicRollVerifiedProtocolAllRolesRefine
theorem generatedCyclicRollPhysicalAllRolesRefine :
    generatedCyclicRollVerifiedProtocol.PhysicalAllRolesRefine 0 3 generatedCyclicRollChoreo :=
  Hibana.physical_verified_protocol_all_roles generatedCyclicRollSignedProtocol.2

-- replace generatedVerifiedProtocolFamily
def generatedProjectionFamily : List Hibana.VerifiedProjectionMember := [
{members}
]

-- replace generatedVerifiedProtocolFamilyCapabilitiesAccepted
theorem generatedProjectionFamilyCapabilitiesAccepted :
    Hibana.checkProjectionFamilyCapabilities generatedProjectionFamily = true := by decide

-- replace generated_verified_protocol_family_covers_core_capabilities
theorem generated_projection_family_covers_core_capabilities :
    Hibana.ProjectionFamilyCapabilityCoverage generatedProjectionFamily :=
  Hibana.checked_projection_family_covers_capabilities generatedProjectionFamilyCapabilitiesAccepted

-- replace generatedStaticDeploymentCertificate
def generatedProjectionDeploymentEntries : List Hibana.StaticDeploymentEntry :=
{entries}

-- replace generatedStaticDeploymentCertificateAccepted
theorem generatedProjectionDeploymentsAccepted :
    Hibana.checkProjectionDeployments (generatedProjectionFamily.map (·.projection))
      generatedProjectionDeploymentEntries = true := by decide

-- replace generated_static_deployment_certificate_refines_exact_family
theorem generated_projection_deployments_refine_exact_family :
    Hibana.ProjectionDeploymentsExact (generatedProjectionFamily.map (·.projection))
      generatedProjectionDeploymentEntries :=
  Hibana.checked_projection_deployments_are_exact _ _ generatedProjectionDeploymentsAccepted

-- replace generatedMissingStaticDeploymentCertificate
def generatedMissingProjectionEntries : List Hibana.StaticDeploymentEntry :=
  generatedProjectionDeploymentEntries.drop 1

-- replace generatedMissingStaticDeploymentCertificateRejected
theorem generatedMissingProjectionDeploymentRejected :
    Hibana.checkProjectionDeployments (generatedProjectionFamily.map (·.projection))
      generatedMissingProjectionEntries = false := by decide

-- replace generatedExtraStaticDeploymentCertificate
def generatedExtraProjectionEntries : List Hibana.StaticDeploymentEntry :=
  generatedProjectionDeploymentEntries ++ [generatedPrimaryStaticDeploymentEntry]

-- replace generatedExtraStaticDeploymentCertificateRejected
theorem generatedExtraProjectionDeploymentRejected :
    Hibana.checkProjectionDeployments (generatedProjectionFamily.map (·.projection))
      generatedExtraProjectionEntries = false := by decide

-- replace generatedCorruptStaticDeploymentCertificate
def generatedCorruptProjectionEntries : List Hibana.StaticDeploymentEntry :=
  { roleImages := generatedPrimaryStaticDeploymentEntry.roleImages.drop 1 } ::
    generatedProjectionDeploymentEntries.drop 1

-- replace generatedCorruptStaticDeploymentCertificateRejected
theorem generatedCorruptProjectionDeploymentRejected :
    Hibana.checkProjectionDeployments (generatedProjectionFamily.map (·.projection))
      generatedCorruptProjectionEntries = false := by decide

-- replace generatedProductionRefinement
theorem generatedProductionRefinement
    (kernel : Hibana.PreparedKernelSemantics)
    (kernelRefinement : Hibana.PreparedKernelRefinement kernel
      generatedVerifiedProtocolPrimary.session
      generatedVerifiedProtocolPrimary.roleCount
      generatedVerifiedProtocolPrimary.choreo)
    (OwnerVerified : Hibana.ProductionKernelOwner → Hibana.PreparedKernelSemantics → Prop)
    (ownerEvidence : Hibana.ProductionOwnerEvidence OwnerVerified generatedProductionKernelArtifact kernel) :
    Hibana.AssumptionIndexedProjectionProductionRefinement OwnerVerified .closing True
      generatedVerifiedProtocolPrimary generatedProjectionFamily generatedProductionDeployment
      generatedProductionKernelArtifact kernel generatedProjectionDeploymentEntries :=
  Hibana.assumption_indexed_qualified_production_refinement
    (by exact List.mem_of_getElem? (i := 0) rfl)
    generated_projection_family_covers_core_capabilities
    generated_projection_deployments_refine_exact_family
    generatedProductionRoleImagesAccepted rfl generatedProductionKernelArtifactAccepted
    kernelRefinement ownerEvidence generated_production_closing_carrier
