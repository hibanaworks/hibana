//! Reuse the same concrete Rust exports as the structural certificate. Each
//! required data declaration is copied exactly once, independently of whether
//! any theorem in the structural artifact succeeds.

use std::{collections::BTreeMap, fmt::Write as _, format, string::String, vec::Vec};

pub(super) const FAMILY: &[(&str, usize)] = &[
    ("", 4),
    ("Rolled", 2),
    ("NestedRolled", 2),
    ("Resolved", 2),
    ("NestedResolved", 2),
    ("RolledResolved", 2),
    ("Rejecting", 2),
    ("CyclicRoll", 3),
];

/// The structural and qualified exporters must name the same participants,
/// protocol order and role counts, even when their acceptance witnesses differ.
pub(super) fn legacy_family_members() -> String {
    FAMILY
        .iter()
        .map(|&(protocol, role_count)| {
            if protocol.is_empty() {
                return String::from("  generatedVerifiedProtocolPrimary");
            }
            let prefix = format!("generated{protocol}");
            format!(
                "  generatedVerifiedProtocolMember {role_count} {prefix}Choreo\n    {prefix}VerifiedProtocol {prefix}VerifiedProtocolAccepted (by decide)"
            )
        })
        .collect::<Vec<_>>()
        .join(",\n")
}

pub(super) fn source(generated: &str) -> String {
    let mut declarations = BTreeMap::new();
    for block in generated.split("\n\n") {
        let Some(header) = block
            .strip_prefix("def ")
            .or_else(|| block.strip_prefix("theorem "))
        else {
            continue;
        };
        let name = header.split_whitespace().next().expect("declaration name");
        assert!(
            declarations.insert(name, block).is_none(),
            "duplicate {name}"
        );
    }
    let mut output = String::from(
        "import Hibana.PhysicalProtocolFamily\n\nset_option maxRecDepth 16000\nset_option maxHeartbeats 0\n\n",
    );
    let mut family = Vec::new();
    let mut identities = Vec::new();
    let mut deployments = Vec::new();
    let mut mutation_lists = String::from(
        r#"def physicalReplaceRollRetirement (d : Hibana.ExactDescriptorCertificate) (field : List Nat) : Hibana.ExactDescriptorCertificate :=
  let atByte := d.image.roleRollScopeOffset + 6
  { d with image := { d.image with roleBytes := (d.image.roleBytes.take atByte) ++ field ++ (d.image.roleBytes.drop (atByte + 4)) } }

"#,
    );
    {
        let mut copy = |name: &str| {
            let block = declarations
                .get(name)
                .unwrap_or_else(|| panic!("missing physical-family input {name}"));
            writeln!(output, "{block}\n").unwrap();
        };
        for &(protocol, role_count) in FAMILY {
            let prefix = format!("generated{protocol}");
            let choreo = format!("{prefix}Choreo");
            let cert = format!("{prefix}VerifiedProtocol");
            copy(&choreo);
            let mut images = Vec::new();
            for role in 0..role_count {
                let exact = format!("{prefix}ProjectionRole{role}Exact");
                copy(&exact);
                images.push(format!("{exact}.image"));
                if protocol == "CyclicRoll" {
                    let names: Vec<_> = declarations
                        .keys()
                        .copied()
                        .filter(|n| n.starts_with(&exact) && n.ends_with("Mismatch"))
                        .collect();
                    let expected = if role == 0 { 15 } else { 18 };
                    assert_eq!(names.len(), expected, "cyclic role {role} mutation domain");
                    for name in &names {
                        copy(name);
                    }
                    let mut cases = names.join(", ");
                    for field in ["[254,255,255,255]", "[0,0,0,0]"] {
                        write!(cases, ", physicalReplaceRollRetirement {exact} {field}").unwrap();
                    }
                    writeln!(
                        mutation_lists,
                        "def physicalRole{role}Mutants : List Hibana.ExactDescriptorCertificate :=\n  [{cases}]\n"
                    )
                    .unwrap();
                }
            }
            copy(&format!("{prefix}Projectability"));
            copy(&cert);
            let mode = if protocol == "CyclicRoll" {
                "physicalFast"
            } else {
                "structural"
            };
            family.push(format!("⟨.{mode}, 0, {role_count}, {choreo}, {cert}⟩"));
            identities.push(format!("({choreo}, {cert})"));
            deployments.push(format!("⟨[{}]⟩", images.join(", ")));
        }
        for name in [
            "generatedProductionCodecEntries",
            "generatedProductionCodecs",
            "generated_production_codec_coverage_for",
        ] {
            copy(name);
        }
    }
    output.push_str(&mutation_lists);
    writeln!(
        output,
        "def physicalFamily : List Hibana.ProtocolProjectionMember :=\n  [{}]\n",
        family.join(",\n   ")
    )
    .unwrap();
    writeln!(
        output,
        "def physicalDeployment : List Hibana.StaticDeploymentEntry :=\n  [{}]\n",
        deployments.join(",\n   ")
    )
    .unwrap();
    writeln!(output, "theorem physicalFamilyIdentityOrder :\n    physicalFamily.map (fun m => (m.choreo,m.certificate)) = [{}] := rfl\n", identities.join(",\n      ")).unwrap();
    output.push_str(include_str!("physical_family.lean"));
    output
}
