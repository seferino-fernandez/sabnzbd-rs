use super::{
    Section, SettingValue, Settings,
    settings::{lookup, writable},
    settings_table::{SETTINGS_TABLE, SettingKind},
};
use serde_json::Value;

const CAPTURES: &[(Section, &str)] = &[
    (Section::Misc, "60-config/01-get-config-misc.json"),
    (Section::Logging, "60-config/02-get-config-logging.json"),
    (Section::Ncenter, "60-config/03-get-config-ncenter.json"),
    (Section::Acenter, "60-config/04-get-config-acenter.json"),
    (Section::Ntfosd, "60-config/05-get-config-ntfosd.json"),
    (Section::Prowl, "60-config/06-get-config-prowl.json"),
    (Section::Pushover, "60-config/07-get-config-pushover.json"),
    (
        Section::Pushbullet,
        "60-config/08-get-config-pushbullet.json",
    ),
    (Section::Apprise, "60-config/09-get-config-apprise.json"),
    (Section::Nscript, "60-config/10-get-config-nscript.json"),
];

/// The `misc` settings that 5.2 added, so the 5.1.3 replies do not have them.
const ADDED_IN_5_2: &[&str] = &[
    "direct_decode",
    "enable_nzbsearch",
    "par2_file_threads",
    "par2_quick_verify",
    "par2_threads",
    "xff_trusted_hosts",
];

#[test]
fn settings_added_in_5_2_are_read_and_all_but_the_protected_one_are_writable() {
    let reply = crate::decode::WireValue::parse(
        br#"{
            "direct_decode": 1,
            "enable_nzbsearch": false,
            "par2_file_threads": 0,
            "par2_quick_verify": true,
            "par2_threads": 4,
            "xff_trusted_hosts": ["172.18.0.5"]
        }"#,
    )
    .unwrap();
    let settings =
        Settings::from_wire(Some(Section::Misc), &reply.object("misc").unwrap()).unwrap();
    for (&name, value) in ADDED_IN_5_2.iter().zip([
        SettingValue::Boolean(true),
        SettingValue::Boolean(false),
        SettingValue::Integer(0),
        SettingValue::Boolean(true),
        SettingValue::Integer(4),
        SettingValue::from(vec!["172.18.0.5"]),
    ]) {
        assert_eq!(settings.get(name), Some(&value), "{name}");
        assert_eq!(
            writable(Section::Misc, name).is_ok(),
            name != "xff_trusted_hosts",
            "{name}"
        );
    }
}

#[test]
fn port_is_a_number_in_both_the_5_1_and_5_2_forms() {
    for reply in [r#"{"port": "8080"}"#, r#"{"port": 8080}"#] {
        let wire = crate::decode::WireValue::parse(reply.as_bytes()).unwrap();
        let settings =
            Settings::from_wire(Some(Section::Misc), &wire.object("misc").unwrap()).unwrap();
        assert_eq!(settings.get("port"), Some(&SettingValue::Integer(8080)));
    }
    // `https_port` is text, but it is a number after SABnzbd picked a free port itself.
    let wire = crate::decode::WireValue::parse(br#"{"https_port": 9443}"#).unwrap();
    let settings = Settings::from_wire(Some(Section::Misc), &wire.object("misc").unwrap()).unwrap();
    assert_eq!(settings.get("https_port"), Some(&"9443".into()));

    let port = writable(Section::Misc, "port").unwrap();
    assert_eq!(port.encode("8080".into()).unwrap(), "8080");
    port.encode("web".into()).unwrap_err();
}

#[test]
fn table_setting_names_are_unique_across_sections() {
    let mut sections_by_name = std::collections::BTreeMap::new();
    for row in SETTINGS_TABLE {
        let previous = sections_by_name.insert(row.name, row.section);
        assert_eq!(
            previous, None,
            "duplicate setting name {} in {}",
            row.name, row.section
        );
    }
}

#[test]
fn table_settings_are_sorted_by_name() {
    assert!(SETTINGS_TABLE.is_sorted_by_key(|row| row.name));
}

#[test]
fn captured_settings_decode_as_their_table_kind() {
    for &(section, file) in CAPTURES {
        let bytes = sabnzbd_test_support::capture(file).unwrap();
        let capture: Value = serde_json::from_slice(&bytes).unwrap();
        let values = capture["config"][section.as_str()].as_object().unwrap();
        let root = crate::decode::WireValue::parse(&bytes)
            .unwrap()
            .object("root")
            .unwrap();
        let section_wire = root
            .object("config")
            .unwrap()
            .object(section.as_str())
            .unwrap();
        let settings = Settings::from_wire(Some(section), &section_wire).unwrap();
        assert_eq!(settings.len(), values.len());
        for name in values.keys() {
            let row = lookup(Some(section), name).unwrap();
            let value = settings.get(name).unwrap();
            assert!(
                match value {
                    SettingValue::Secret(_) => row.secret,
                    SettingValue::Boolean(_) =>
                        !row.secret && matches!(row.kind, SettingKind::Boolean),
                    SettingValue::Integer(_) =>
                        !row.secret && matches!(row.kind, SettingKind::Integer),
                    SettingValue::Decimal(_) =>
                        !row.secret && matches!(row.kind, SettingKind::Decimal),
                    SettingValue::Text(_) => !row.secret && matches!(row.kind, SettingKind::Text),
                    SettingValue::List(_) => !row.secret && matches!(row.kind, SettingKind::List),
                },
                "{name}"
            );
        }
    }
}

#[test]
fn the_table_matches_the_5_1_replies_apart_from_settings_added_in_5_2() {
    let mut captured = std::collections::BTreeSet::new();
    for &(section, file) in CAPTURES {
        let capture: Value =
            serde_json::from_slice(&sabnzbd_test_support::capture(file).unwrap()).unwrap();
        for name in capture["config"][section.as_str()]
            .as_object()
            .unwrap()
            .keys()
        {
            captured.insert((section.as_str(), name.clone()));
        }
    }
    for row in SETTINGS_TABLE {
        assert_eq!(
            captured.remove(&(row.section, row.name.to_owned())),
            !ADDED_IN_5_2.contains(&row.name),
            "{}.{}",
            row.section,
            row.name
        );
    }
    assert!(captured.is_empty());
}
