//! Keep the unqualified source available for diagnosis. Emit its unaffected
//! declarations verbatim, and explicitly replace every declaration depending
//! on one of the four disproved structural checks.
use std::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

fn members() -> String {
    super::physical_family::FAMILY.iter().map(|&(name, roles)| {
        if name.is_empty() {
            return "  generatedVerifiedProtocolPrimary.asStructural".to_string();
        }
        let prefix = format!("generated{name}");
        if name == "CyclicRoll" {
            return format!("  Hibana.VerifiedProjectionMember.fromPhysical 0 {roles} {prefix}Choreo\n    {prefix}VerifiedProtocol {prefix}SignedProtocol.2 generatedProductionCodecs\n    (generated_production_codec_coverage_for _ (by decide))");
        }
        format!("  (generatedVerifiedProtocolMember {roles} {prefix}Choreo\n    {prefix}VerifiedProtocol {prefix}VerifiedProtocolAccepted (by decide)).asStructural")
    }).collect::<Vec<_>>().join(",\n")
}

fn deployment_entries(physical: &str) -> &str {
    let header = "def physicalDeployment : List Hibana.StaticDeploymentEntry :=\n";
    let (_, entries) = physical.split_once(header).expect("qualified deployment");
    entries.split_once("\n\n").expect("deployment terminator").0
}

fn replacements(physical: &str) -> BTreeMap<String, String> {
    let mut changes = BTreeMap::new();
    for block in include_str!("qualified_production.lean")
        .split("-- replace ")
        .skip(1)
    {
        let (prior, body) = block.split_once('\n').expect("replacement declaration");
        if prior.contains("{role}") {
            for role in 0..3 {
                let role = role.to_string();
                assert!(
                    changes
                        .insert(
                            prior.replace("{role}", &role),
                            body.replace("{role}", &role)
                        )
                        .is_none()
                );
            }
        } else {
            let body = body
                .replace("{members}", &members())
                .replace("{entries}", deployment_entries(physical));
            assert!(changes.insert(prior.to_string(), body).is_none());
        }
    }
    assert_eq!(
        changes.len(),
        21,
        "fifteen theorems and six prerequisite definitions"
    );
    changes
}

fn declaration_name(line: &str) -> Option<&str> {
    line.strip_prefix("def ")
        .or_else(|| line.strip_prefix("theorem "))
        .and_then(|tail| tail.split_whitespace().next())
}

pub(super) fn source(legacy: &str, physical: &str) -> String {
    let mut changes = replacements(physical);
    let mut out = String::new();
    let mut replaced = false;
    let mut retained = 0;
    for line in legacy.split_inclusive('\n') {
        if let Some(name) = declaration_name(line) {
            replaced = false;
            if let Some(body) = changes.remove(name) {
                out.push_str(body.trim_end());
                out.push_str("\n\n");
                replaced = true;
                continue;
            }
            retained += usize::from(line.starts_with("theorem "));
        } else if line.starts_with("#eval ") {
            replaced = false;
        }
        if replaced {
            let expected_continuation = line.starts_with(char::is_whitespace)
                || line.starts_with('}')
                || line.starts_with(']')
                || line.starts_with("--");
            assert!(
                expected_continuation,
                "unexpected top-level command in replaced declaration: {line}"
            );
        } else {
            if line == "import Hibana.MainTheorems\n" {
                out.push_str(line);
                out.push_str("import Hibana.QualifiedProduction\n");
            } else if line.starts_with("#eval IO.println ") {
                out.push_str(&line.replace("exact-descriptors=22", "structural-descriptors=19 physical-descriptors=3")
                    .replace("agreement=static-exact-family", "structural-protocols=7 physical-protocols=1 agreement=branch-indexed-family"));
            } else {
                out.push_str(line);
            }
        }
    }
    assert!(
        changes.is_empty(),
        "missing legacy declarations: {changes:?}"
    );
    assert_eq!(retained, 475, "unchanged proof declarations");
    out
}
