//! THIRD_PARTY_LICENSES.md must list every crate of Cargo.lock (regenerate with
//! `python3 scripts/third_party_licenses.py generate`).

#[test]
fn every_locked_crate_is_listed_with_its_licence() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let doc = std::fs::read_to_string(root.join("THIRD_PARTY_LICENSES.md")).unwrap();
    let mut missing = vec![];
    let mut n = 0;
    for block in lock.split("[[package]]").skip(1) {
        // (a package from a registry has a `source`; the workspace's own crates do not)
        if !block.contains("\nsource = ") {
            continue;
        }
        let field = |k: &str| {
            block
                .lines()
                .find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix(" = \"")).and_then(|r| r.strip_suffix('"')))
                .unwrap_or("")
                .to_string()
        };
        let (name, version) = (field("name"), field("version"));
        n += 1;
        if !doc.contains(&format!("| `{name}` | {version} |")) {
            missing.push(format!("{name} {version}"));
        }
    }
    assert!(n > 100, "read {n} packages");
    assert!(missing.is_empty(), "not in THIRD_PARTY_LICENSES.md: {missing:?}");
}
