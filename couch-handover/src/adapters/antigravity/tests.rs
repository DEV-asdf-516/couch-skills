use super::records::KNOWN_TYPES;

#[test]
fn every_known_type_is_documented() {
    let document = include_str!("../../../references/providers.md");
    let section = document.split("\n## Antigravity\n").nth(1).unwrap();
    for (place, name, rule) in KNOWN_TYPES {
        let result = match rule {
            Some(reason) => format!("excluded: `{reason}` |"),
            None => "mapped: ".to_owned(),
        };
        let entry = format!("| {place} | `{name}` | {result}");
        assert!(section.contains(&entry), "{entry}");
    }
}
