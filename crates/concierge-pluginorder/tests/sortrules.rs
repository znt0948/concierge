//! Hermetic tests for the native sort-rule parser + name matcher.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use concierge_pluginorder::sortrules::SortRules;

const YAML: &str = r"
common:
  - &qc
    util: 'FO4Edit'
groups:
  - name: 'default'
  - name: 'CC'
    after: [ 'default' ]
plugins:
  - name: 'DLCCoast.esm'
    after: [ 'DLCworkshop01.esm' ]
    dirty:
      - <<: *qc
        crc: 0xF1F28026
        itm: 83
        udr: 86
  - name: 'DLCNukaWorld.esm'
    tag: [ Relev ]
  - name: 'cc[A-Z]{3}FO4[0-9]{3}.*\.es(l|m)'
    group: 'CC'
";

#[test]
fn parses_plugins_groups_dirty_tags() {
    let ml = SortRules::parse(YAML).unwrap();
    assert_eq!(ml.groups.len(), 2);
    assert_eq!(ml.plugins.len(), 3);
    let coast = ml.for_plugin("DLCCoast.esm");
    assert_eq!(coast.len(), 1);
    assert_eq!(coast[0].after[0].name(), "DLCworkshop01.esm");
    assert_eq!(coast[0].dirty[0].itm, 83);
    assert_eq!(coast[0].dirty[0].udr, 86);
    assert_eq!(coast[0].dirty[0].crc, Some(0xF1F2_8026));
    let nuka = ml.for_plugin("DLCNukaWorld.esm");
    assert_eq!(nuka[0].tag[0].name(), "Relev");
}

#[test]
fn regex_names_match_creation_club() {
    let ml = SortRules::parse(YAML).unwrap();
    let cc = ml.for_plugin("ccBGSFO4115-X02.esl");
    assert_eq!(cc.len(), 1);
    assert_eq!(cc[0].group.as_deref(), Some("CC"));
    assert!(ml
        .for_plugin("DLCRobot.esm")
        .iter()
        .all(|p| p.group.as_deref() != Some("CC")));
    assert_eq!(ml.for_plugin("dlccoast.esm").len(), 1);
}

// The real LOOT masterlists (e.g. loot/skyrimse) reuse whole entries through
// merge keys; serde_yaml ignores `<<`, so the merged-in fields used to vanish
// and entries whose only `name` came from the anchor failed the untagged
// `StrOr` match entirely.
const MERGED: &str = r#"
common:
  - &PapyrusUtil
    name: 'SKSE/Plugins/PapyrusUtil.dll'
    display: '[Papyrus Util](https://www.nexusmods.com/skyrimspecialedition/mods/164)'
  - &quickClean
    util: 'SSEEdit'
    itm: 0
plugins:
  - name: 'Merged.esp'
    req:
      - <<: *PapyrusUtil
        condition: 'active("DynDOLOD.esm")'
    dirty:
      - <<: *quickClean
        crc: 0x17AB5E20
        itm: 334
        udr: 92
  - name: 'Override.esp'
    after:
      - <<: *PapyrusUtil
        name: 'explicit.esp'
  - name: 'Multi.esp'
    req:
      - <<: [ *PapyrusUtil, *quickClean ]
"#;

#[test]
fn merge_keys_resolve_anchor_only_fields() {
    let ml = SortRules::parse(MERGED).unwrap();
    let merged = ml.for_plugin("Merged.esp");
    assert_eq!(merged.len(), 1);
    // `name` exists only in the anchor; the literal entry has `<<` + `condition`.
    assert_eq!(merged[0].req[0].name(), "SKSE/Plugins/PapyrusUtil.dll");
    // dirty: explicit keys override the anchor's defaults.
    assert_eq!(merged[0].dirty[0].itm, 334);
    assert_eq!(merged[0].dirty[0].udr, 92);
    assert_eq!(merged[0].dirty[0].crc, Some(0x17AB_5E20));
}

#[test]
fn merge_keys_explicit_keys_win() {
    let ml = SortRules::parse(MERGED).unwrap();
    let over = ml.for_plugin("Override.esp");
    assert_eq!(over.len(), 1);
    assert_eq!(over[0].after[0].name(), "explicit.esp");
}

#[test]
fn merge_keys_accept_a_sequence_of_mappings() {
    let ml = SortRules::parse(MERGED).unwrap();
    let multi = ml.for_plugin("Multi.esp");
    assert_eq!(multi.len(), 1);
    // First source wins; both anchors merge into one entry.
    assert_eq!(multi[0].req[0].name(), "SKSE/Plugins/PapyrusUtil.dll");
}
