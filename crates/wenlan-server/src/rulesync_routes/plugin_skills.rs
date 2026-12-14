// SPDX-License-Identifier: Apache-2.0
//! Names of skills found in local plugin caches. This reads directory metadata
//! only and never claims that a cached plugin is enabled or active.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use axum::http::HeaderMap;
use wenlan_types::held_skills::PluginSkills;

const MAX_ENTRIES: usize = 4096;
const MAX_SKILLS: usize = 1024;
const MAX_LABEL_BYTES: usize = 96;

#[derive(Debug, Clone, PartialEq, Eq)]
struct PluginCache {
    tool: &'static str,
    root: PathBuf,
}

fn plugin_cache_roots(
    home: Option<&Path>,
    codex_home: Option<&Path>,
    claude_config_dir: Option<&Path>,
) -> Vec<PluginCache> {
    let mut roots = Vec::new();
    if let Some(root) = codex_home
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".codex")))
    {
        roots.push(PluginCache {
            tool: "codexcli",
            root: root.join("plugins/cache"),
        });
    }
    if let Some(root) = claude_config_dir
        .map(Path::to_path_buf)
        .or_else(|| home.map(|home| home.join(".claude")))
    {
        roots.push(PluginCache {
            tool: "claudecode",
            root: root.join("plugins/cache"),
        });
    }
    roots
}

fn plugin_roots_for_home(
    home: &Path,
    isolated: bool,
    codex_home: Option<&Path>,
    claude_config_dir: Option<&Path>,
) -> Vec<PluginCache> {
    if isolated {
        plugin_cache_roots(Some(home), None, None)
    } else {
        plugin_cache_roots(Some(home), codex_home, claude_config_dir)
    }
}

fn scan_if_person(
    headers: &HeaderMap,
    scan: impl FnOnce() -> Vec<PluginSkills>,
) -> Option<Vec<PluginSkills>> {
    crate::memory_routes::caller_is_person(headers).then(scan)
}

pub(super) async fn for_caller(headers: &HeaderMap) -> Option<Vec<PluginSkills>> {
    let headers = headers.clone();
    tokio::task::spawn_blocking(move || {
        scan_if_person(&headers, || {
            let Ok(home) = super::super::Setup::tool_home() else {
                return Vec::new();
            };
            let isolated =
                std::env::var_os("WENLAN_DEV_STATE_DIR").is_some_and(|value| !value.is_empty());
            let tool_roots =
                wenlan_types::session_context::TranscriptRoots::from_env(Some(home.clone()));
            let roots = plugin_roots_for_home(
                &home,
                isolated,
                tool_roots.codex_dir.as_deref(),
                tool_roots.claude_dir.as_deref(),
            );
            scan_plugin_caches(&roots)
        })
    })
    .await
    .unwrap_or(None)
}

fn scan_plugin_caches(roots: &[PluginCache]) -> Vec<PluginSkills> {
    let mut entries = BTreeSet::new();
    let mut budget = MAX_ENTRIES;
    for root in roots {
        scan_one_cache(root, &mut budget, &mut entries);
        if budget == 0 || entries.len() >= MAX_SKILLS {
            break;
        }
    }

    let mut markets_by_plugin: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (tool, market, plugin, _) in &entries {
        markets_by_plugin
            .entry((tool.clone(), plugin.clone()))
            .or_default()
            .insert(market.clone());
    }
    let mut groups: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (tool, market, plugin, name) in entries {
        let key = if markets_by_plugin
            .get(&(tool.clone(), plugin.clone()))
            .is_some_and(|markets| markets.len() > 1)
        {
            format!("{plugin}@{market}")
        } else {
            plugin
        };
        groups.entry((tool, key)).or_default().insert(name);
    }
    groups
        .into_iter()
        .map(|((tool, plugin), names)| PluginSkills {
            tool: tool.to_owned(),
            plugin,
            names: names.into_iter().collect(),
        })
        .collect()
}

fn scan_one_cache(
    cache: &PluginCache,
    budget: &mut usize,
    out: &mut BTreeSet<(String, String, String, String)>,
) {
    let markets = child_directories(&cache.root, budget);
    for (market, market_path) in markets {
        for (plugin, plugin_path) in child_directories(&market_path, budget) {
            if plugin.eq_ignore_ascii_case("wenlan") {
                continue;
            }
            for (_version, version_path) in child_directories(&plugin_path, budget) {
                let skills_dir = version_path.join("skills");
                for (name, skill_path) in child_directories(&skills_dir, budget) {
                    if !regular_file_without_symlink_ancestors(&skill_path.join("SKILL.md")) {
                        continue;
                    }
                    out.insert((cache.tool.to_owned(), market.clone(), plugin.clone(), name));
                    if out.len() >= MAX_SKILLS {
                        return;
                    }
                }
            }
        }
    }
}

fn child_directories(parent: &Path, budget: &mut usize) -> Vec<(String, PathBuf)> {
    if *budget == 0 || !real_directory_without_symlink_ancestors(parent) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut children = Vec::new();
    for entry in entries {
        if *budget == 0 {
            break;
        }
        *budget -= 1;
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !kind.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !is_safe_label(&name) {
            continue;
        }
        let path = entry.path();
        if real_directory_without_symlink_ancestors(&path) {
            children.push((name, path));
        }
    }
    children.sort_by(|a, b| a.0.cmp(&b.0));
    children
}

fn is_safe_label(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_LABEL_BYTES
        || !value.as_bytes()[0].is_ascii_alphanumeric()
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    if [
        "secret",
        "token",
        "password",
        "credential",
        "apikey",
        "api_key",
        "akia",
        "ghp_",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return false;
    }
    !wenlan_core::rulesync_personal::credentials::contains_credential_bytes(value.as_bytes())
}

fn real_directory_without_symlink_ancestors(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => current.push(component.as_os_str()),
            Component::Prefix(_) => {
                current.push(component.as_os_str());
                continue;
            }
            Component::Normal(part) => current.push(part),
            Component::CurDir => continue,
            Component::ParentDir => return false,
        }
        let Ok(metadata) = fs::symlink_metadata(&current) else {
            return false;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return false;
        }
    }
    true
}

fn regular_file_without_symlink_ancestors(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if !real_directory_without_symlink_ancestors(parent) {
        return false;
    }
    fs::symlink_metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && !metadata.file_type().is_symlink())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;
    use std::cell::Cell;

    fn canonical_tempdir() -> (tempfile::TempDir, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let canonical = fs::canonicalize(temp.path()).unwrap();
        (temp, canonical)
    }

    fn add_skill(cache: &Path, market: &str, plugin: &str, version: &str, name: &str) {
        let skill = cache
            .join(market)
            .join(plugin)
            .join(version)
            .join("skills")
            .join(name);
        fs::create_dir_all(&skill).unwrap();
        fs::write(
            skill.join("SKILL.md"),
            "SECRET_MARKER in content must not be read",
        )
        .unwrap();
    }

    #[test]
    fn discovers_cached_plugin_names_and_collapses_versions() {
        let (_temp, root) = canonical_tempdir();
        let home = root.join("home");
        let codex_home = home.join("codex-custom");
        let claude_home = home.join("claude-custom");
        let default_codex = home.join(".codex");
        let codex_cache = codex_home.join("plugins/cache");
        let claude_cache = claude_home.join("plugins/cache");
        add_skill(&codex_cache, "acme", "writer", "1.0.0", "draft");
        add_skill(&codex_cache, "acme", "writer", "2.0.0", "draft");
        add_skill(&codex_cache, "acme", "writer", "2.0.0", "outline");
        add_skill(
            &default_codex.join("plugins/cache"),
            "acme",
            "ignored",
            "1",
            "hidden",
        );
        add_skill(&claude_cache, "acme", "writer", "1.0.0", "draft");
        add_skill(&claude_cache, "other", "writer", "1.0.0", "draft");
        add_skill(&claude_cache, "acme", "wenlan", "1.0.0", "brief");

        let roots = plugin_cache_roots(Some(&home), Some(&codex_home), Some(&claude_home));
        let found = scan_plugin_caches(&roots);
        assert_eq!(
            found,
            [
                PluginSkills {
                    tool: "claudecode".into(),
                    plugin: "writer@acme".into(),
                    names: vec!["draft".into()],
                },
                PluginSkills {
                    tool: "claudecode".into(),
                    plugin: "writer@other".into(),
                    names: vec!["draft".into()],
                },
                PluginSkills {
                    tool: "codexcli".into(),
                    plugin: "writer".into(),
                    names: vec!["draft".into(), "outline".into()],
                },
            ]
        );
    }

    #[test]
    fn home_defaults_and_tool_overrides_select_only_their_cache_roots() {
        let (_temp, root) = canonical_tempdir();
        let home = root.join("home");
        let codex_override = root.join("codex-override");
        let claude_override = root.join("claude-override");
        let defaults = plugin_roots_for_home(&home, false, None, None);
        assert_eq!(defaults[0].root, home.join(".codex/plugins/cache"));
        assert_eq!(defaults[1].root, home.join(".claude/plugins/cache"));
        let overrides =
            plugin_roots_for_home(&home, false, Some(&codex_override), Some(&claude_override));
        assert_eq!(overrides[0].root, codex_override.join("plugins/cache"));
        assert_eq!(overrides[1].root, claude_override.join("plugins/cache"));
    }

    #[test]
    fn scratch_daemon_uses_its_isolated_ai_home_not_process_home_overrides() {
        let (_temp, root) = canonical_tempdir();
        let home = root.join("state/ai-tools/home");
        let real_home = root.join("real-home");
        let real_codex = real_home.join("codex");
        let real_claude = real_home.join("claude");
        let isolated = plugin_roots_for_home(&home, true, Some(&real_codex), Some(&real_claude));
        assert_eq!(isolated[0].root, home.join(".codex/plugins/cache"));
        assert_eq!(isolated[1].root, home.join(".claude/plugins/cache"));
        assert_ne!(isolated[0].root, real_codex.join("plugins/cache"));
        assert_ne!(isolated[1].root, real_claude.join("plugins/cache"));
    }

    #[test]
    fn unsafe_or_secret_like_labels_and_skill_contents_never_appear() {
        let (_temp, root) = canonical_tempdir();
        let cache = root.join("home/.codex/plugins/cache");
        add_skill(&cache, "acme", "safe-plugin", "1", "safe-skill");
        add_skill(
            &cache,
            "acme",
            "safe-plugin",
            "1",
            "openai-platform-api-key",
        );
        add_skill(&cache, "acme", "zz_secret_marker", "1", "other");
        add_skill(&cache, "acme", "safe-plugin", "1", "AKIAABCDEFGHIJKLMNOP");
        let found = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache,
        }]);
        let json = serde_json::to_string(&found).unwrap();
        assert!(json.contains("safe-skill"), "{json}");
        assert!(json.contains("openai-platform-api-key"), "{json}");
        assert!(!json.contains("SECRET_MARKER"), "{json}");
        assert!(!json.contains("zz_secret_marker"), "{json}");
        assert!(!json.contains("AKIA"), "{json}");
        assert!(!json.contains(root.to_str().unwrap()), "{json}");
    }

    #[test]
    fn only_a_person_without_an_agent_name_gets_plugin_scan_results() {
        let called = Cell::new(false);
        let unmarked = HeaderMap::new();
        assert!(scan_if_person(&unmarked, || {
            called.set(true);
            Vec::new()
        })
        .is_none());
        assert!(!called.get());

        let mut ai = HeaderMap::new();
        ai.insert(
            wenlan_types::requests::CALLER_HEADER,
            HeaderValue::from_static(wenlan_types::requests::PERSON_CALLER_VALUE),
        );
        ai.insert("x-agent-name", HeaderValue::from_static("codex"));
        assert!(scan_if_person(&ai, || {
            called.set(true);
            Vec::new()
        })
        .is_none());
        assert!(!called.get());

        let mut person = HeaderMap::new();
        person.insert(
            wenlan_types::requests::CALLER_HEADER,
            HeaderValue::from_static(wenlan_types::requests::PERSON_CALLER_VALUE),
        );
        assert!(scan_if_person(&person, Vec::new).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_ancestors_and_skill_directories_are_skipped() {
        use std::os::unix::fs::symlink;

        let (_temp, root) = canonical_tempdir();
        let real_home = root.join("real-home");
        let cache = real_home.join(".codex/plugins/cache");
        add_skill(&cache, "acme", "writer", "1", "real");
        let linked_home = root.join("linked-home");
        symlink(&real_home, &linked_home).unwrap();
        let linked_cache = linked_home.join(".codex/plugins/cache");
        assert!(scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: linked_cache,
        }])
        .is_empty());

        let external = root.join("external");
        add_skill(&external, "acme", "writer", "1", "external");
        let skill_link = cache.join("acme/writer/1/skills/linked");
        symlink(external.join("acme/writer/1/skills/external"), &skill_link).unwrap();
        let found = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache,
        }]);
        assert_eq!(found[0].names, ["real"]);
    }
}
