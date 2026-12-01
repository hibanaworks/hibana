open Hibana

theorem physicalFamilySourceChecks : physicalFamily.all ProtocolProjectionMember.sourceCheck = true := by
  native_decide

-- Separate kernel reductions retain the same checks for every list element.
theorem physicalFamilyDescriptorChecks : physicalFamily.all ProtocolProjectionMember.descriptorCheck = true := by
  simp only [physicalFamily, List.all_cons, List.all_nil, Bool.and_eq_true, and_true]
  repeat' apply And.intro
  all_goals as_aux_lemma => decide

theorem physicalFamilyQualified : ProjectionFamilyRefines physicalFamily :=
  a_checked_projection_family_refines physicalFamilySourceChecks physicalFamilyDescriptorChecks

theorem physicalFamilyCapabilityCoverage :
    ∀ capability ∈ requiredProtocolCapabilities, ∃ m ∈ physicalFamily, m.choreo.hasCapability capability = true := by
  have h : requiredProtocolCapabilities.all (fun k => physicalFamily.any fun m => m.choreo.hasCapability k) = true := by decide
  intro k hk
  exact List.any_eq_true.mp (List.all_eq_true.mp h k hk)

theorem physicalFamilyCodecCoverage : ∀ m ∈ physicalFamily, VerifiedCodecCoverage m.choreo generatedProductionCodecs := by
  have all : physicalFamily.all (fun m => m.choreo.globalEvents.all fun e =>
      decide (e.schema = 0 ∨ e.schema = 6 ∨ e.schema = 7)) = true := by decide
  intro m hm
  apply generated_production_codec_coverage_for
  intro e he
  exact of_decide_eq_true (List.all_eq_true.mp (List.all_eq_true.mp all m hm) e he)

theorem physicalCyclicRolesAccepted :
    generatedCyclicRollVerifiedProtocol.descriptors.map (·.physicalFastCheck) = [true,true,true] := by decide

theorem physicalCyclicLegacyRolesRejected :
    generatedCyclicRollVerifiedProtocol.descriptors.map (·.check) = [false,false,false] := by decide

theorem physicalCyclicLegacyBundleRejected :
    generatedCyclicRollVerifiedProtocol.check 0 3 generatedCyclicRollChoreo = false := by
  have h : checkDescriptorCertificates generatedCyclicRollChoreo 0 generatedCyclicRollVerifiedProtocol.descriptors = false := by decide
  simp [VerifiedProtocolCertificate.check,h]

theorem physicalCyclicBundleAccepted :
    generatedCyclicRollVerifiedProtocol.physicalFastCheck 0 3 generatedCyclicRollChoreo = true := by
  let m : ProtocolProjectionMember := ⟨.physicalFast, 0, 3, generatedCyclicRollChoreo, generatedCyclicRollVerifiedProtocol⟩
  have atM : m ∈ physicalFamily := List.mem_of_getElem? (i := 7) rfl
  have src := List.all_eq_true.mp physicalFamilySourceChecks m atM
  have desc := List.all_eq_true.mp physicalFamilyDescriptorChecks m atM
  simpa [m,VerifiedProtocolCertificate.physicalFastCheck,ProtocolProjectionMember.sourceCheck,
    ProtocolProjectionMember.descriptorCheck,Bool.and_assoc] using (Bool.and_eq_true_iff.mpr ⟨src,desc⟩)

theorem physicalCyclicAllRolesRefine :
    generatedCyclicRollVerifiedProtocol.PhysicalAllRolesRefine 0 3 generatedCyclicRollChoreo :=
  physical_verified_protocol_all_roles physicalCyclicBundleAccepted

theorem physicalCyclicMutationsWithinDomain :
    (physicalRole0Mutants ++ physicalRole1Mutants ++ physicalRole2Mutants).all (·.physicalFastDomain) = true := by decide

theorem physicalCyclicRole0MutationsRejected : physicalRole0Mutants.all (fun d => !d.physicalFastCheck) = true := by
  simp only [physicalRole0Mutants, List.all_cons, List.all_nil, Bool.and_eq_true, and_true]
  repeat' apply And.intro
  all_goals as_aux_lemma => decide
theorem physicalCyclicRole1MutationsRejected : physicalRole1Mutants.all (fun d => !d.physicalFastCheck) = true := by
  simp only [physicalRole1Mutants, List.all_cons, List.all_nil, Bool.and_eq_true, and_true]
  repeat' apply And.intro
  all_goals as_aux_lemma => decide
theorem physicalCyclicRole2MutationsRejected : physicalRole2Mutants.all (fun d => !d.physicalFastCheck) = true := by
  simp only [physicalRole2Mutants, List.all_cons, List.all_nil, Bool.and_eq_true, and_true]
  repeat' apply And.intro
  all_goals as_aux_lemma => decide

theorem physicalDeploymentsExact : ProjectionDeploymentsExact physicalFamily physicalDeployment :=
  checked_projection_deployments_are_exact _ _ (by decide)

theorem physicalDeploymentMissingRejected : checkProjectionDeployments physicalFamily physicalDeployment.tail = false := by decide
theorem physicalDeploymentReorderedRejected :
    checkProjectionDeployments physicalFamily (physicalDeployment.reverse) = false := by decide
theorem physicalDeploymentCorruptRejected :
    let ds := physicalDeployment[7]'(by decide)
    let im := ds.roleImages[0]'(by decide)
    let entry := {ds with roleImages := ds.roleImages.set 0 {im with roleBytes := im.roleBytes.set 0 255}}
    checkProjectionDeployments physicalFamily (physicalDeployment.set 7 entry) = false := by decide

theorem physicalOutsideScopeRejected :
    let d := generatedCyclicRollProjectionRole0Exact
    ({d with choreo := d.choreo.seq (.send 1 0 7 0)} : ExactDescriptorCertificate).physicalFastCheck = false := by decide
