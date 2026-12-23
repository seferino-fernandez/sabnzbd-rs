use super::{
    Section, SettingValue, Settings,
    settings::lookup,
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
    let credential = crate::Credential::api_key("test");
    for &(section, file) in CAPTURES {
        let bytes = sabnzbd_test_support::capture(file).unwrap();
        let capture: Value = serde_json::from_slice(&bytes).unwrap();
        let values = capture["config"][section.as_str()].as_object().unwrap();
        let root =
            crate::decode::WireValue::parse(&bytes, crate::redact::Redactor::new(&credential))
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
fn every_table_setting_appears_in_its_section_capture() {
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
    assert_eq!(SETTINGS_TABLE.len(), 307);
    for row in SETTINGS_TABLE {
        assert!(
            captured.remove(&(row.section, row.name.to_owned())),
            "{}.{}",
            row.section,
            row.name
        );
    }
    assert!(captured.is_empty());
}
