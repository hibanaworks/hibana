mod lean_audit;
use lean_audit::*;
use std::{collections::BTreeMap, fs::OpenOptions, io::Write, path::Path};
const BEGIN: &str = "HIBANA_GENERATED_CLAIM_SURFACE_BEGIN";
const END: &str = "HIBANA_GENERATED_CLAIM_SURFACE_END";
const FAMILIES: &[&str] = &[
    "",
    "Resolved",
    "Rejecting",
    "Rolled",
    "RolledResolved",
    "NestedResolved",
    "NestedRolled",
    "CyclicRoll",
];
fn exact_certificates() -> Names {
    let mut result = Names::new();
    for (family, count) in FAMILIES.iter().zip([4, 2, 2, 2, 2, 2, 2, 3]) {
        for role in 0..count {
            result.insert(format!(
                "generated{family}ProjectionRole{role}ExactAccepted"
            ));
        }
    }
    result.extend(names(&[
        "generatedFullRoleDomainProjectionRole254ExactAccepted",
        "generatedFullRoleDomainProjectionRole255ExactAccepted",
        "generatedLaneMatchingProjectionRole3ExactAccepted",
    ]));
    result
}
fn certificates(kind: &str) -> Names {
    FAMILIES
        .iter()
        .map(|f| format!("generated{f}{kind}Accepted"))
        .collect()
}
fn kernel_production() -> Names {
    names(&[
        "generatedProductionKernelArtifactAccepted",
        "generated_production_protocol_cases_refine_prepared_kernels",
        "generated_production_codec_coverage_for",
        "generated_production_codec_coverage",
        "generated_production_closing_carrier",
    ])
}
fn native_production() -> Names {
    names(&[
        "generatedVerifiedProtocolFamilyCapabilitiesAccepted",
        "generated_verified_protocol_family_covers_core_capabilities",
        "generatedStaticDeploymentCertificateAccepted",
        "generated_static_deployment_certificate_refines_exact_family",
        "generatedProductionRoleImagesAccepted",
    ])
}
fn rejections() -> Names {
    names(&[
        "generatedMissingStaticDeploymentCertificateRejected",
        "generatedExtraStaticDeploymentCertificateRejected",
        "generatedCorruptStaticDeploymentCertificateRejected",
    ])
}
fn is_exact(name: &str) -> bool {
    let Some(stem) = name
        .strip_prefix("generated")
        .and_then(|s| s.strip_suffix("ExactAccepted"))
    else {
        return false;
    };
    let Some((_, role)) = stem.rsplit_once("ProjectionRole") else {
        return false;
    };
    !role.is_empty() && role.chars().all(|c| c.is_ascii_digit())
}
fn classify(theorems: &Names) -> AuditResult<(Names, Names)> {
    let exact = theorems.iter().filter(|n| is_exact(n)).cloned().collect();
    let projectability = theorems
        .iter()
        .filter(|n| n.starts_with("generated") && n.ends_with("ProjectabilityAccepted"))
        .cloned()
        .collect();
    let verified = theorems
        .iter()
        .filter(|n| n.starts_with("generated") && n.ends_with("VerifiedProtocolAccepted"))
        .cloned()
        .collect();
    same_inventory("generated exact certificate", &exact, &exact_certificates())?;
    same_inventory(
        "generated projectability",
        &projectability,
        &certificates("Projectability"),
    )?;
    same_inventory(
        "generated verified protocol",
        &verified,
        &certificates("VerifiedProtocol"),
    )?;
    let mut kernel: Names = exact.union(&kernel_production()).cloned().collect();
    let mut native: Names = projectability.union(&verified).cloned().collect();
    native.extend(native_production());
    let contract: Names = kernel.union(&native).cloned().collect();
    require(
        contract.len() == 48,
        format!(
            "expected 48 generated contract theorems, found {}",
            contract.len()
        ),
    )?;
    require(
        contract.is_subset(theorems),
        format!(
            "generated contract theorem inventory changed: missing={:?}",
            contract.difference(theorems).collect::<Vec<_>>()
        ),
    )?;
    for n in theorems.difference(&contract) {
        if n.ends_with("ProjectabilityEnsuresGlobalProgress")
            || n.ends_with("VerifiedProtocolAllRolesRefine")
            || rejections().contains(n)
        {
            native.insert(n.clone());
        } else {
            kernel.insert(n.clone());
        }
    }
    Ok((kernel, native))
}
fn expected_owners(theorem: &str) -> AuditResult<Names> {
    let verified = certificates("VerifiedProtocol");
    if certificates("Projectability").contains(theorem) || verified.contains(theorem) {
        return Ok(names(&[theorem]));
    }
    if theorem == "generatedProductionRoleImagesAccepted" {
        return Ok(names(&["generatedVerifiedProtocolAccepted"]));
    }
    if native_production().contains(theorem) || rejections().contains(theorem) {
        return Ok(verified);
    }
    for (ending, suffix) in [
        (
            "ProjectabilityEnsuresGlobalProgress",
            "EnsuresGlobalProgress",
        ),
        ("VerifiedProtocolAllRolesRefine", "AllRolesRefine"),
    ] {
        if theorem.ends_with(ending) {
            return Ok(names(&[&format!(
                "{}Accepted",
                theorem.strip_suffix(suffix).unwrap()
            )]));
        }
    }
    Err(format!(
        "generated theorem is not classified as native: {theorem}"
    ))
}
const SIGNED_CLAIMS: &[(&str, &str)] = &[
    (
        "generatedCyclicRollProjectionRole0ExactAccepted",
        "generatedCyclicRollProjectionRole0SignedProjection",
    ),
    (
        "generatedCyclicRollProjectionRole1ExactAccepted",
        "generatedCyclicRollProjectionRole1SignedProjection",
    ),
    (
        "generatedCyclicRollProjectionRole2ExactAccepted",
        "generatedCyclicRollProjectionRole2SignedProjection",
    ),
    (
        "generatedCyclicRollProjectionRole0ExactRefines",
        "generatedCyclicRollProjectionRole0PhysicalRefines",
    ),
    (
        "generatedCyclicRollProjectionRole1ExactRefines",
        "generatedCyclicRollProjectionRole1PhysicalRefines",
    ),
    (
        "generatedCyclicRollProjectionRole2ExactRefines",
        "generatedCyclicRollProjectionRole2PhysicalRefines",
    ),
    (
        "generatedCyclicRollVerifiedProtocolAccepted",
        "generatedCyclicRollSignedProtocol",
    ),
    (
        "generatedCyclicRollVerifiedProtocolAllRolesRefine",
        "generatedCyclicRollPhysicalAllRolesRefine",
    ),
    (
        "generatedVerifiedProtocolFamilyCapabilitiesAccepted",
        "generatedProjectionFamilyCapabilitiesAccepted",
    ),
    (
        "generated_verified_protocol_family_covers_core_capabilities",
        "generated_projection_family_covers_core_capabilities",
    ),
    (
        "generatedStaticDeploymentCertificateAccepted",
        "generatedProjectionDeploymentsAccepted",
    ),
    (
        "generated_static_deployment_certificate_refines_exact_family",
        "generated_projection_deployments_refine_exact_family",
    ),
    (
        "generatedMissingStaticDeploymentCertificateRejected",
        "generatedMissingProjectionDeploymentRejected",
    ),
    (
        "generatedExtraStaticDeploymentCertificateRejected",
        "generatedExtraProjectionDeploymentRejected",
    ),
    (
        "generatedCorruptStaticDeploymentCertificateRejected",
        "generatedCorruptProjectionDeploymentRejected",
    ),
];

/// Bound unchanged proof terms to the archived Rust artifact. A declaration
/// extends through the next top-level declaration or emitted status command.
fn source_theorem_blocks(source: &str) -> AuditResult<BTreeMap<String, &str>> {
    let mut result = BTreeMap::new();
    let mut current = None;
    let mut p = 0;
    for line in source.split_inclusive('\n') {
        let head = line.strip_prefix("theorem ");
        if head.is_some() || line.starts_with("def ") || line.starts_with("#eval ") {
            if let Some((name, start)) = current.take() {
                require(
                    result.insert(name, &source[start..p]).is_none(),
                    "duplicate historical declaration",
                )?;
            }
            if let Some(rest) = head {
                let name = rest.split_whitespace().next().ok_or("empty theorem name")?;
                current = Some((name.to_owned(), p));
            }
        }
        p += line.len();
    }
    if let Some((name, start)) = current {
        require(
            result.insert(name, &source[start..]).is_none(),
            "duplicate last historical declaration",
        )?;
    }
    Ok(result)
}

fn typed_blocks(surface: &str) -> AuditResult<BTreeMap<String, String>> {
    let mut parts = BTreeMap::<String, String>::new();
    let mut active = None;
    for line in surface.split_inclusive('\n') {
        let top = line.trim_start_matches('@');
        if let Some((name, _)) = top.split_once(" :")
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && !name.is_empty()
        {
            require(!parts.contains_key(name), "duplicate archived claim type")?;
            active = Some(name.to_owned());
        }
        let n = active.as_ref().ok_or("missing claim type header")?;
        parts.entry(n.clone()).or_default().push_str(line);
    }
    Ok(parts)
}

fn verify_retained_blocks<V: PartialEq>(
    what: &str,
    legacy: &BTreeMap<String, V>,
    current: &BTreeMap<String, V>,
) -> AuditResult<()> {
    require(
        legacy.len() == 490 && current.len() == 491,
        format!("unexpected {what} inventory"),
    )?;
    let mut retained = 0;
    for (n, v) in legacy {
        if SIGNED_CLAIMS.iter().any(|pair| pair.0 == n) {
            continue;
        }
        require(
            current.get(n) == Some(v),
            format!("changed original {what}: {n}"),
        )?;
        retained += 1;
    }
    require(
        retained == 475,
        format!("expected 475 unchanged {what} declarations"),
    )
}

fn qualified_name(old: &str) -> String {
    SIGNED_CLAIMS
        .iter()
        .find(|pair| pair.0 == old)
        .map_or(old, |pair| pair.1)
        .to_owned()
}

fn historical_name(signed: &str) -> String {
    SIGNED_CLAIMS
        .iter()
        .find(|pair| pair.1 == signed)
        .map_or(signed, |pair| pair.0)
        .to_owned()
}

fn classify_qualified(theorems: &Names) -> AuditResult<(Names, Names)> {
    require(
        theorems.contains("generatedProductionRefinement"),
        "missing assumption-indexed production theorem",
    )?;
    for &(old, new) in SIGNED_CLAIMS {
        require(
            !theorems.contains(old) && theorems.contains(new),
            format!("missing explicit replacement: {old} -> {new}"),
        )?;
    }
    let historical: Names = theorems
        .iter()
        .filter(|n| n.as_str() != "generatedProductionRefinement")
        .map(|n| historical_name(n))
        .collect();
    require(
        historical.len() == 490,
        "qualified translation must retain all 490 historical claims",
    )?;
    let (kernel, native) = classify(&historical)?;
    let kernel = kernel.iter().map(|n| qualified_name(n)).collect();
    let mut native: Names = native.iter().map(|n| qualified_name(n)).collect();
    native.insert("generatedProductionRefinement".into());
    Ok((kernel, native))
}

fn qualified_owners(theorem: &str) -> AuditResult<Names> {
    let original = if theorem == "generatedProductionRefinement" {
        certificates("VerifiedProtocol")
    } else {
        expected_owners(&historical_name(theorem))?
    };
    Ok(original.iter().map(|n| qualified_name(n)).collect())
}

const PHYSICAL_DECISION: &str = "physicalFamilySourceChecks";
const PHYSICAL_NATIVE: &[&str] = &[
    PHYSICAL_DECISION,
    "physicalFamilyQualified",
    "physicalCyclicBundleAccepted",
    "physicalCyclicAllRolesRefine",
];

#[derive(Clone, Copy)]
enum AuditMode {
    Kernel(usize),
    Physical(usize),
    Production,
    Qualified,
}

fn physical_decision_owner(_: &str) -> AuditResult<Names> {
    Ok(names(&[PHYSICAL_DECISION]))
}

fn validate_axioms(
    parsed: &BTreeMap<String, Names>,
    kernel: &Names,
    native: &Names,
) -> AuditResult<()> {
    validate_axioms_with(parsed, kernel, native, expected_owners)
}

fn validate_axioms_with(
    parsed: &BTreeMap<String, Names>,
    kernel: &Names,
    native: &Names,
    required_owners: impl Fn(&str) -> AuditResult<Names>,
) -> AuditResult<()> {
    let expected = kernel.union(native).cloned().collect();
    same_inventory(
        "generated axiom",
        &parsed.keys().cloned().collect(),
        &expected,
    )?;
    for (name, axioms) in parsed {
        let mut owners = Names::new();
        for axiom in axioms {
            if let Some(owner) = native_owner(axiom) {
                owners.insert(owner.to_owned());
            } else {
                require(
                    matches!(axiom.as_str(), "propext" | "Quot.sound"),
                    format!("generated theorem {name} gained forbidden axiom: {axiom}"),
                )?;
            }
        }
        if kernel.contains(name) {
            require(
                owners.is_empty(),
                format!(
                    "kernel-checked generated theorem {name} depends on native_decide: {owners:?}"
                ),
            )?;
        }
        if native.contains(name) {
            require(
                !owners.is_empty(),
                format!("native generated theorem {name} lost its explicit native boundary"),
            )?;
            same_inventory(
                &format!("native generated theorem {name} closure dependencies"),
                &owners,
                &required_owners(name)?,
            )?;
        }
    }
    Ok(())
}
fn validate_surface(actual: &str, expected: &str, theorems: &Names) -> AuditResult<()> {
    same_inventory(
        "generated claim surface",
        &claim_names(actual, false)?,
        theorems,
    )?;
    check_surface(actual, expected)
}
fn checked_source(generated: &Path, expected_decisions: usize) -> AuditResult<String> {
    let source = read(generated)?;
    let code = erase_non_code(&source)?;
    let tokens = PROOF_TOKENS
        .iter()
        .chain(GENERATOR_TOKENS)
        .copied()
        .chain(["example"])
        .collect::<Vec<_>>();
    if let Some(token) = forbidden(&code, &tokens) {
        return Err(format!(
            "generated Lean contains a forbidden declaration, anonymous proof, or proof escape: {token:?}"
        ));
    }
    let count = code.matches("native_decide").count();
    require(
        count == expected_decisions,
        format!("expected {expected_decisions} explicit native decisions, found {count}"),
    )?;
    Ok(source)
}
fn audit(
    generated: &Path,
    root: &Path,
    snapshot: &Path,
    mode: AuditMode,
    write_snapshot: bool,
) -> AuditResult<i32> {
    let (count, decisions) = match mode {
        AuditMode::Qualified => (491, 16),
        AuditMode::Kernel(count) => (count, 0),
        AuditMode::Physical(count) => (count, 1),
        AuditMode::Production => (490, 16),
    };
    let source = checked_source(generated, decisions)?;
    if matches!(mode, AuditMode::Qualified) {
        let legacy = read(&generated.with_file_name("GeneratedStructuralLegacy.lean"))?;
        verify_retained_blocks(
            "proof body",
            &source_theorem_blocks(&legacy)?,
            &source_theorem_blocks(&source)?,
        )?;
    }
    let theorems = theorem_names(&source)?;
    let expected = if write_snapshot {
        require(!snapshot.exists(), "refusing to overwrite a claim snapshot")?;
        None
    } else {
        Some(read(snapshot)?)
    };
    let expected_names = match &expected {
        Some(surface) => claim_names(surface, false)?,
        None => theorems.clone(),
    };
    require(
        expected_names.len() == count,
        format!(
            "claim snapshot must name exactly {count} theorems, found {}",
            expected_names.len()
        ),
    )?;
    same_inventory("generated theorem", &theorems, &expected_names)?;
    let (kernel, native) = match mode {
        AuditMode::Qualified => classify_qualified(&theorems)?,
        AuditMode::Kernel(_) => (theorems.clone(), Names::new()),
        AuditMode::Production => classify(&theorems)?,
        AuditMode::Physical(_) => {
            let native = names(PHYSICAL_NATIVE);
            require(
                native.is_subset(&theorems),
                "missing physical family native declaration",
            )?;
            (theorems.difference(&native).cloned().collect(), native)
        }
    };
    let mut audit_source = source + &format!("\n#eval IO.println \"{BEGIN}\"\n");
    for n in &theorems {
        audit_source += &format!("#check @{n}\n");
    }
    audit_source += &format!("#eval IO.println \"{END}\"\n");
    for n in &theorems {
        audit_source += &format!("#print axioms {n}\n");
    }
    let output = run_lean(root, &audit_source)?;
    print!("{}", String::from_utf8_lossy(&output.stdout));
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    if !output.status.success() {
        return Ok(output.status.code().unwrap_or(1));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|e| e.to_string())?;
    let actual = extract_claim_surface(&stdout, BEGIN, END)?;
    if matches!(mode, AuditMode::Qualified) {
        let prior = read(&root.join("claims/generated-claim-surface.txt"))?;
        verify_retained_blocks(
            "claim type",
            &typed_blocks(&prior)?,
            &typed_blocks(&actual)?,
        )?;
    }
    same_inventory(
        "generated claim surface",
        &claim_names(&actual, false)?,
        &theorems,
    )?;
    let parsed = parse_generated_axioms(&stdout)?;
    if matches!(mode, AuditMode::Physical(_)) {
        validate_axioms_with(&parsed, &kernel, &native, physical_decision_owner)?;
    } else if matches!(mode, AuditMode::Qualified) {
        validate_axioms_with(&parsed, &kernel, &native, qualified_owners)?;
    } else {
        validate_axioms(&parsed, &kernel, &native)?;
    }
    let expected = match expected {
        Some(expected) => expected,
        None => {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(snapshot)
                .map_err(|error| error.to_string())?
                .write_all(actual.as_bytes())
                .map_err(|error| error.to_string())?;
            read(snapshot)?
        }
    };
    validate_surface(&actual, &expected, &theorems)?;
    match mode {
        AuditMode::Qualified => println!(
            "Generated Lean qualified production audit passed theorems={} kernel={} native={} retained=475 replacement-claims=15 production-refinement=1 native-decisions=16 claims={}",
            theorems.len(),
            kernel.len(),
            native.len(),
            theorems.len()
        ),
        AuditMode::Kernel(_) => println!(
            "Generated Lean kernel artifact audit passed artifact={} theorems={} claims={}",
            generated.file_stem().unwrap_or_default().to_string_lossy(),
            theorems.len(),
            theorems.len()
        ),
        AuditMode::Physical(_) => println!(
            "Generated Lean physical family audit passed theorems={} kernel={} native={} native-decisions=1 claims={}",
            theorems.len(),
            kernel.len(),
            native.len(),
            theorems.len()
        ),
        AuditMode::Production => println!(
            "Generated Lean axiom audit passed theorems={} kernel={} native={} contracts=48 obligations={} native-decisions=16 claims={}",
            theorems.len(),
            kernel.len(),
            native.len(),
            theorems.len() - 48,
            theorems.len()
        ),
    }
    Ok(0)
}
fn check_physical_mutants() -> AuditResult<()> {
    let kernel = names(&["physicalKernelControl"]);
    let native = names(PHYSICAL_NATIVE);
    let decision = format!("{PHYSICAL_DECISION}._native.native_decide.ax_1");
    let mut reports: BTreeMap<_, _> = native
        .iter()
        .map(|name| (name.clone(), names(&[&decision])))
        .collect();
    reports.insert("physicalKernelControl".into(), Names::new());
    validate_axioms_with(&reports, &kernel, &native, physical_decision_owner)?;
    reports.insert("physicalKernelControl".into(), names(&[&decision]));
    require(
        validate_axioms_with(&reports, &kernel, &native, physical_decision_owner).is_err(),
        "accepted physical native contamination",
    )?;
    reports.insert("physicalKernelControl".into(), Names::new());
    reports.insert(
        PHYSICAL_DECISION.into(),
        names(&["unrelated._native.native_decide.ax_1"]),
    );
    require(
        validate_axioms_with(&reports, &kernel, &native, physical_decision_owner).is_err(),
        "accepted substituted physical native owner",
    )
}

fn check_qualified_mutants() -> AuditResult<()> {
    let theorem = "generatedProductionRefinement";
    let native = names(&[theorem]);
    let kernel = names(&["generatedCyclicRollProjectionRole0SignedProjection"]);
    let attributed: Names = qualified_owners(theorem)?
        .iter()
        .map(|owner| format!("{owner}._native.native_decide.ax_1"))
        .collect();
    require(
        attributed.len() == 8,
        "expected each of the eight protocol owners",
    )?;
    let mut reports = BTreeMap::from([
        (theorem.into(), attributed.clone()),
        (
            "generatedCyclicRollProjectionRole0SignedProjection".into(),
            Names::new(),
        ),
    ]);
    validate_axioms_with(&reports, &kernel, &native, qualified_owners)?;
    let removed = "generatedCyclicRollSignedProtocol._native.native_decide.ax_1";
    require(
        reports.get_mut(theorem).unwrap().remove(removed),
        "missing physical owner",
    )?;
    require(
        validate_axioms_with(&reports, &kernel, &native, qualified_owners).is_err(),
        "accepted incomplete final production native owners",
    )?;
    reports
        .get_mut(theorem)
        .unwrap()
        .insert("generatedCyclicRollVerifiedProtocolAccepted._native.native_decide.ax_1".into());
    require(
        validate_axioms_with(&reports, &kernel, &native, qualified_owners).is_err(),
        "accepted the disproved legacy cyclic owner",
    )?;
    reports.insert(theorem.into(), attributed);
    reports
        .get_mut("generatedCyclicRollProjectionRole0SignedProjection")
        .unwrap()
        .insert(removed.into());
    require(
        validate_axioms_with(&reports, &kernel, &native, qualified_owners).is_err(),
        "accepted native dependency in kernel signed descriptor decision",
    )
}

fn self_test() -> AuditResult<()> {
    check_qualified_mutants()?;
    check_physical_mutants()?;
    let mut theorems = exact_certificates();
    theorems.extend(certificates("Projectability"));
    theorems.extend(certificates("VerifiedProtocol"));
    theorems.extend(kernel_production());
    theorems.extend(native_production());
    theorems.extend(rejections());
    theorems.extend(names(&[
        "generatedProjectabilityEnsuresGlobalProgress",
        "generatedVerifiedProtocolAllRolesRefine",
    ]));
    let (kernel, native) = classify(&theorems)?;
    let mut output = String::new();
    for n in &kernel {
        output += &format!("'{n}' does not depend on any axioms\n");
    }
    for n in &native {
        let axioms = expected_owners(n)?
            .iter()
            .map(|o| format!("{o}._native.native_decide.ax_1"))
            .collect::<Vec<_>>()
            .join(", ");
        output += &format!("'{n}' depends on axioms: [{axioms}]\n");
    }
    let parsed = parse_generated_axioms(&output)?;
    validate_axioms(&parsed, &kernel, &native)?;
    let mut contamination = parsed.clone();
    contamination
        .get_mut(kernel.first().unwrap())
        .unwrap()
        .insert("generatedVerifiedProtocolAccepted._native.native_decide.ax_1".into());
    require(
        validate_axioms(&contamination, &kernel, &native).is_err(),
        "accepted native contamination",
    )?;
    let mut wrong = parsed.clone();
    wrong.insert(
        "generatedProjectabilityAccepted".into(),
        names(&["generatedResolvedProjectabilityAccepted._native.native_decide.ax_1"]),
    );
    require(
        validate_axioms(&wrong, &kernel, &native).is_err(),
        "accepted substituted closure",
    )?;
    let mut missing = parsed.clone();
    missing.insert("generatedProjectabilityAccepted".into(), Names::new());
    require(
        validate_axioms(&missing, &kernel, &native).is_err(),
        "accepted missing native boundary",
    )?;
    let claim = extract_claim_surface(
        &format!("noise\n{BEGIN}\nalpha : True\n@beta : False\n{END}\nnoise"),
        BEGIN,
        END,
    )?;
    validate_surface(
        &claim,
        "alpha : True\n@beta : False\n",
        &names(&["alpha", "beta"]),
    )?;
    require(
        validate_surface(
            &claim,
            "alpha : False\n@beta : False\n",
            &names(&["alpha", "beta"]),
        )
        .is_err(),
        "accepted weakened theorem type",
    )?;
    for (code, tokens) in [
        ("example : True := by trivial", &["example"][..]),
        ("private axiom hidden : False", PROOF_TOKENS),
        ("run_cmd synthesizeClaim", GENERATOR_TOKENS),
    ] {
        require(
            forbidden(code, tokens).is_some(),
            "accepted forbidden source token",
        )?;
    }
    let mut unknown = parsed.clone();
    unknown
        .get_mut(kernel.first().unwrap())
        .unwrap()
        .insert("Classical.choice".into());
    require(
        validate_axioms(&unknown, &kernel, &native).is_err(),
        "accepted unknown axiom",
    )?;
    let mut missing_report = parsed.clone();
    missing_report.pop_first();
    require(
        validate_axioms(&missing_report, &kernel, &native).is_err(),
        "accepted missing axiom report",
    )?;
    require(
        parse_generated_axioms(
            "'a' does not depend on any axioms\n'a' does not depend on any axioms\n",
        )
        .is_err(),
        "accepted duplicate report",
    )?;
    require(
        claim_names("a : True\na : True\n", false).is_err(),
        "accepted duplicate claims",
    )?;
    let empty = parse_generated_axioms("'a' depends on axioms: []\n")?;
    require(
        validate_axioms(&empty, &names(&["a"]), &Names::new()).is_err(),
        "accepted empty dependency entry",
    )?;
    for suffix in ["1", "1_1", "12_3_45"] {
        let name = format!("a._native.native_decide.ax_{suffix}");
        require(
            native_owner(&name) == Some("a"),
            "rejected native decision identifier",
        )?;
    }
    for axiom in [
        "a._native.native_decide.ax_",
        "a._native.native_decide.ax_x",
        "a._native.native_decide.ax_1x",
        "a._native.native_decide.ax___",
        "a._native.native_decide.ax__1",
        "a._native.native_decide.ax_1_",
        "a._native.native_decide.ax_1__1",
    ] {
        require(
            native_owner(axiom).is_none(),
            "accepted malformed native axiom",
        )?;
    }
    Ok(())
}
fn main_result(args: &[String]) -> AuditResult<i32> {
    match args {
        [flag] if flag == "--self-test" => {
            self_test()?;
            println!("Generated Lean axiom audit self-test passed");
            Ok(0)
        }
        [mode, generated, root, snapshot, count]
            if matches!(
                mode.as_str(),
                "--kernel" | "--write-kernel" | "--physical" | "--write-physical"
            ) =>
        {
            let count = count
                .parse()
                .map_err(|_| format!("invalid theorem count: {count}"))?;
            let profile = if mode.ends_with("physical") {
                AuditMode::Physical(count)
            } else {
                AuditMode::Kernel(count)
            };
            audit(
                Path::new(generated),
                Path::new(root),
                Path::new(snapshot),
                profile,
                matches!(mode.as_str(), "--write-kernel" | "--write-physical"),
            )
        }
        [mode, generated, root, snapshot]
            if matches!(mode.as_str(), "--qualified" | "--write-qualified") =>
        {
            audit(
                Path::new(generated),
                Path::new(root),
                Path::new(snapshot),
                AuditMode::Qualified,
                mode == "--write-qualified",
            )
        }
        [mode, generated, root, snapshot] if mode == "--write-generated" => audit(
            Path::new(generated),
            Path::new(root),
            Path::new(snapshot),
            AuditMode::Production,
            true,
        ),
        [generated, root, snapshot] => audit(
            Path::new(generated),
            Path::new(root),
            Path::new(snapshot),
            AuditMode::Production,
            false,
        ),
        _ => {
            eprintln!(
                "usage: check-generated-lean-axioms --self-test | [--write-generated|--qualified|--write-qualified] GENERATED PROOF_DIR CLAIM_SNAPSHOT | --kernel|--write-kernel|--physical|--write-physical GENERATED PROOF_DIR CLAIM_SNAPSHOT EXPECTED_THEOREMS"
            );
            Ok(2)
        }
    }
}
fn main() {
    let code = match main_result(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Generated Lean axiom audit failed: {e}");
            1
        }
    };
    std::process::exit(code);
}
#[cfg(test)]
mod tests {
    #[test]
    fn self_tests() {
        super::self_test().unwrap();
    }
}
