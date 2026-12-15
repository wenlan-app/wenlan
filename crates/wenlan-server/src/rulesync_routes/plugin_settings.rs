// SPDX-License-Identifier: Apache-2.0
//! Explicit plugin enablement in local user settings. Missing or invalid settings are unknown.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use crate::rulesync_apply::{FileRoot, Snapshot};

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

pub(super) fn enabled_plugins(cache: &super::PluginCache) -> BTreeMap<String, bool> {
    read_enabled_plugins(cache).unwrap_or_default()
}

fn read_enabled_plugins(cache: &super::PluginCache) -> Option<BTreeMap<String, bool>> {
    // Only the cache layout we constructed identifies the corresponding config root.
    if !cache.root.is_absolute()
        || cache
            .root
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        || !cache.root.ends_with(Path::new("plugins/cache"))
    {
        return None;
    }
    let config_root = cache.root.parent()?.parent()?;
    let (name, is_codex) = match cache.tool {
        "codexcli" => ("config.toml", true),
        "claudecode" => ("settings.json", false),
        _ => return None,
    };
    let root = FileRoot::open(config_root).ok()?;
    let path = Path::new(name);
    if root.file_stamp(path).ok()??.1 > MAX_CONFIG_BYTES {
        return None;
    }
    let Snapshot::File { bytes, .. } = root.read_personal_file(path, false).ok()? else {
        return None;
    };
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return None;
    }
    if is_codex {
        let config: toml::Value = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
        let plugins = config.get("plugins")?.as_table()?;
        Some(
            plugins
                .iter()
                .filter_map(|(id, value)| {
                    if valid_id(id) {
                        Some((id.clone(), value.get("enabled")?.as_bool()?))
                    } else {
                        None
                    }
                })
                .collect(),
        )
    } else {
        let config: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
        let plugins = config.get("enabledPlugins")?.as_object()?;
        Some(
            plugins
                .iter()
                .filter_map(|(id, value)| {
                    if valid_id(id) {
                        Some((id.clone(), value.as_bool()?))
                    } else {
                        None
                    }
                })
                .collect(),
        )
    }
}

fn valid_id(id: &str) -> bool {
    let Some((plugin, market)) = id.split_once('@') else {
        return false;
    };
    super::is_safe_label(plugin) && super::is_safe_label(market)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn cache(root: &Path, tool: &'static str) -> super::super::PluginCache {
        super::super::PluginCache {
            tool,
            root: root.join("plugins/cache"),
        }
    }

    #[test]
    fn reads_only_explicit_booleans_for_exact_ids() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("config.toml"),
            r#"
[plugins."one@market"]
enabled = true
[plugins."two@market"]
enabled = false
[plugins."missing@market"]
other = true
[plugins."bad@market@extra"]
enabled = true
"#,
        )
        .unwrap();
        let expected = BTreeMap::from([
            ("one@market".to_owned(), true),
            ("two@market".to_owned(), false),
        ]);
        assert_eq!(enabled_plugins(&cache(dir.path(), "codexcli")), expected);
        fs::write(dir.path().join("settings.json"), r#"{"enabledPlugins":{"one@market":true,"two@market":false,"missing@market":"true","bad@market@extra":true}}"#).unwrap();
        assert_eq!(enabled_plugins(&cache(dir.path(), "claudecode")), expected);
    }

    #[test]
    fn missing_invalid_and_oversized_settings_are_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path(), "claudecode");
        assert!(enabled_plugins(&cache).is_empty());
        fs::write(dir.path().join("settings.json"), "{").unwrap();
        assert!(enabled_plugins(&cache).is_empty());
        fs::write(
            dir.path().join("settings.json"),
            vec![b' '; MAX_CONFIG_BYTES as usize + 1],
        )
        .unwrap();
        assert!(enabled_plugins(&cache).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_config_files() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let settings = dir.path().join("settings.json");
        fs::write(&source, r#"{"enabledPlugins":{"one@market":true}}"#).unwrap();
        symlink(&source, &settings).unwrap();
        assert!(enabled_plugins(&cache(dir.path(), "claudecode")).is_empty());
        fs::remove_file(&settings).unwrap();
        fs::hard_link(&source, &settings).unwrap();
        assert!(enabled_plugins(&cache(dir.path(), "claudecode")).is_empty());
    }
}
