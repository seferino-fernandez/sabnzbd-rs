//! Keep the published installation requirements in sync with Cargo.

const README: &str = include_str!("../README.md");

#[cfg(feature = "config")]
#[test]
fn readme_features_match_manifest() {
    use std::collections::{BTreeMap, BTreeSet};

    let manifest: toml::Table = include_str!("../Cargo.toml").parse().unwrap();
    let features = manifest["features"].as_table().unwrap();
    let defaults: BTreeSet<_> = features["default"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature.as_str().unwrap())
        .collect();
    let expected: BTreeMap<_, _> = features
        .keys()
        .filter(|name| *name != "default")
        .map(|name| (name.as_str(), defaults.contains(name.as_str())))
        .collect();

    let (_, table) = README.split_once("| Feature | Default | Adds |\n").unwrap();
    let mut documented = BTreeMap::new();
    for row in table
        .lines()
        .skip(1)
        .take_while(|line| line.starts_with('|'))
    {
        let mut cells = row.trim_matches('|').split('|').map(str::trim);
        let name = cells
            .next()
            .unwrap()
            .strip_prefix('`')
            .unwrap()
            .strip_suffix('`')
            .unwrap();
        let default = cells.next().unwrap();
        assert!(matches!(default, "yes" | "no"));
        assert!(documented.insert(name, default == "yes").is_none());
    }
    assert_eq!(documented, expected);
}

#[test]
fn readme_msrv_matches_package_rust_version() {
    let (_, requirement) = README
        .split_once("minimum supported Rust version (MSRV) is ")
        .unwrap();
    let version = requirement
        .split_whitespace()
        .next()
        .unwrap()
        .trim_end_matches(',');
    assert_eq!(version, env!("CARGO_PKG_RUST_VERSION"));
}
