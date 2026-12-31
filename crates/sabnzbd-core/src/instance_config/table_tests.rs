use super::{Section, SettingValue, Settings, settings::writable, settings_table::SETTINGS_TABLE};

/// The `misc` settings that 5.2 added.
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
