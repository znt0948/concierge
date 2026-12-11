//! Native parser for the community CC0 sort-rule format (the public masterlist
//! metadata used across the ecosystem). We read only what a load-order sort and
//! dirty/tag surfacing need: per-plugin `after`/`req`/`group`/`tag`/`dirty`, and
//! the group graph. Anchors resolve within the cached single document; YAML
//! merge keys (`<<`) are expanded on the value tree before the typed parse.

use serde::Deserialize;
use serde_yaml::Value;

#[derive(Debug, Default, Deserialize)]
pub struct SortRules {
    #[serde(default)]
    pub groups: Vec<GroupDef>,
    #[serde(default)]
    pub plugins: Vec<PluginMeta>,
}

#[derive(Debug, Deserialize)]
pub struct GroupDef {
    pub name: String,
    #[serde(default)]
    pub after: Vec<StrOr>,
}

#[derive(Debug, Deserialize)]
pub struct PluginMeta {
    pub name: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub after: Vec<StrOr>,
    #[serde(default)]
    pub req: Vec<StrOr>,
    #[serde(default)]
    pub tag: Vec<StrOr>,
    #[serde(default)]
    pub dirty: Vec<DirtyInfo>,
}

#[derive(Debug, Deserialize)]
pub struct DirtyInfo {
    /// CRC-32 of the plugin before cleaning (YAML `0x…` int).
    #[serde(default)]
    pub crc: Option<u64>,
    #[serde(default)]
    pub itm: u64,
    #[serde(default)]
    pub udr: u64,
    #[serde(default)]
    pub nav: u64,
}

/// A masterlist reference is either a bare string or a `{name, …}` map.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum StrOr {
    Str(String),
    Map {
        name: String,
        #[serde(default)]
        #[allow(dead_code)]
        display: Option<String>,
    },
}

impl StrOr {
    pub fn name(&self) -> &str {
        match self {
            Self::Str(s) | Self::Map { name: s, .. } => s,
        }
    }
}

/// Recursively resolve YAML merge keys (`<<`) on a `serde_yaml::Value` tree.
///
/// Per the YAML merge spec: explicit keys of the receiving mapping win, and
/// among the merged mappings earlier ones win. Anchor aliases are already
/// resolved by the loader; only the `<<` indirection is handled here. A merge
/// value is either one mapping or a sequence of mappings; anything else is
/// ignored (lenient, like LOOT's own loader).
fn expand_merge_keys(value: Value) -> Value {
    match value {
        Value::Mapping(mut map) => {
            for v in map.values_mut() {
                *v = expand_merge_keys(std::mem::take(v));
            }
            let merge_key = Value::String("<<".to_string());
            if let Some(sources) = map.remove(&merge_key) {
                let sources: Vec<Value> = match sources {
                    Value::Sequence(seq) => seq,
                    Value::Mapping(_) => vec![sources],
                    _ => Vec::new(),
                };
                for src in sources {
                    if let Value::Mapping(entries) = src {
                        for (k, v) in entries {
                            // Explicit keys win; among sources, earlier wins.
                            map.entry(k).or_insert(v);
                        }
                    }
                }
            }
            Value::Mapping(map)
        }
        Value::Sequence(seq) => Value::Sequence(seq.into_iter().map(expand_merge_keys).collect()),
        Value::Tagged(mut tagged) => {
            tagged.value = expand_merge_keys(std::mem::take(&mut tagged.value));
            Value::Tagged(tagged)
        }
        other => other,
    }
}

impl SortRules {
    pub fn parse(yaml: &str) -> Result<Self, String> {
        // LOOT masterlists reuse blocks through anchors and YAML merge keys
        // (`<<: *anchor`). serde_yaml resolves aliases but not merge keys, so
        // expand them on the untyped value tree first: a `req` entry like
        // `- <<: *PapyrusUtil` carries its `name` only inside the anchor, and
        // the untagged `StrOr` otherwise fails to match any variant.
        let value: Value = serde_yaml::from_str(yaml).map_err(|e| e.to_string())?;
        serde_yaml::from_value(expand_merge_keys(value)).map_err(|e| e.to_string())
    }

    /// Metadata for a plugin, matching literal names case-insensitively and
    /// regex `name` entries against the filename.
    pub fn for_plugin(&self, filename: &str) -> Vec<&PluginMeta> {
        self.plugins
            .iter()
            .filter(|p| name_matches(&p.name, filename))
            .collect()
    }
}

/// A masterlist `name` is a regex when it contains regex metacharacters;
/// otherwise a case-insensitive literal (LOOT's rule). Regex names are
/// anchored `^…$`, case-insensitive (the `regex` crate — MIT/Apache).
fn name_matches(pattern: &str, filename: &str) -> bool {
    let is_regex = pattern.bytes().any(|b| {
        matches!(
            b,
            b'[' | b']'
                | b'.'
                | b'*'
                | b'+'
                | b'\\'
                | b'?'
                | b'('
                | b')'
                | b'|'
                | b'^'
                | b'$'
                | b'{'
                | b'}'
        )
    });
    if !is_regex {
        return pattern.eq_ignore_ascii_case(filename);
    }
    regex::RegexBuilder::new(&format!("^(?:{pattern})$"))
        .case_insensitive(true)
        .build()
        .is_ok_and(|re| re.is_match(filename))
}
