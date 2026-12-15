// SPDX-License-Identifier: Apache-2.0
//! Local plugin cache metadata and connector names from the normal settings reader.
//! Neither source proves that an app has enabled a plugin or connected to a service.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::rulesync_apply::{FileRoot, Snapshot};
use axum::http::HeaderMap;
use wenlan_core::rulesync_settings::personal::Catalog;
use wenlan_types::held_skills::{LocalConnector, PluginSkills};

#[path = "plugin_icons.rs"]
mod plugin_icons;
#[path = "plugin_settings.rs"]
mod plugin_settings;

#[derive(Default)]
struct Metadata {
    label: Option<String>,
    description: Option<String>,
    enabled: Option<bool>,
    icon: Option<String>,
    skills: BTreeMap<String, String>,
    skill_descriptions: BTreeMap<String, String>,
    connectors: BTreeSet<String>,
}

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

fn scan_if_person<T>(headers: &HeaderMap, scan: impl FnOnce() -> T) -> Option<T> {
    crate::memory_routes::caller_is_person(headers).then(scan)
}

pub(super) async fn for_caller(
    headers: &HeaderMap,
) -> Option<(Vec<PluginSkills>, Option<Vec<LocalConnector>>)> {
    let headers = headers.clone();
    tokio::task::spawn_blocking(move || {
        scan_if_person(&headers, || {
            let home = super::super::Setup::tool_home().ok()?;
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
            Some((scan_plugin_caches(&roots), scan_connectors(&home)))
        })
        .flatten()
    })
    .await
    .unwrap_or(None)
}

pub(super) fn held_icons(skills: &[super::HeldSkill]) -> BTreeMap<String, String> {
    skills
        .iter()
        .filter_map(|skill| {
            plugin_icons::held(&skill.bytes).map(|icon| (skill.summary.name.clone(), icon))
        })
        .collect()
}

fn scan_connectors(home: &Path) -> Option<Vec<LocalConnector>> {
    let catalog = Catalog::read(home).ok()?;
    let root = FileRoot::open_home(home).ok()?;
    let mut names = BTreeSet::new();
    for location in catalog.locations {
        if let Ok(file) = super::super::personal_settings::read(home, &root, &location) {
            for name in file.doc.mcp_server_names(location.tool) {
                if is_safe_label(name) {
                    names.insert((location.tool.to_owned(), name.to_owned()));
                }
            }
        }
    }
    Some(
        names
            .into_iter()
            .map(|(tool, name)| LocalConnector { tool, name })
            .collect(),
    )
}

fn scan_plugin_caches(roots: &[PluginCache]) -> Vec<PluginSkills> {
    let mut entries = BTreeSet::new();
    let mut budget = MAX_ENTRIES;
    let mut metadata = BTreeMap::new();
    for root in roots {
        scan_one_cache(root, &mut budget, &mut entries, &mut metadata);
        if budget == 0 || entries.len() >= MAX_SKILLS {
            break;
        }
    }

    let mut markets_by_plugin: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (_, market, plugin, _) in &entries {
        markets_by_plugin
            .entry(plugin.clone())
            .or_default()
            .insert(market.clone());
    }
    let mut groups: BTreeMap<(String, String), PluginSkills> = BTreeMap::new();
    for (tool, market, plugin, name) in entries {
        let key = if markets_by_plugin
            .get(&plugin)
            .is_some_and(|markets| markets.len() > 1)
        {
            format!("{plugin}@{market}")
        } else {
            plugin.clone()
        };
        let row = groups
            .entry((tool.clone(), key.clone()))
            .or_insert_with(|| {
                let meta = metadata
                    .remove(&(tool.clone(), market.clone(), plugin))
                    .unwrap_or_default();
                PluginSkills {
                    market: Some(market),
                    description: meta.description,
                    display_name: meta.label,
                    configured_enabled: meta.enabled,
                    icon_png: meta.icon,
                    skill_icons: meta.skills,
                    skill_descriptions: meta.skill_descriptions,
                    connectors: meta.connectors.into_iter().collect(),
                    tool,
                    plugin: key,
                    names: Vec::new(),
                }
            });
        if let Some(name) = name {
            row.names.push(name);
        }
    }
    groups.into_values().collect()
}

// Never return the manifest, arbitrary paths or a remote URL.
fn read_json(root: &FileRoot, path: &Path, limit: usize) -> Option<serde_json::Value> {
    let relative = path.strip_prefix(root.path()).ok()?;
    if root.file_stamp(relative).ok()??.1 > limit as u64 {
        return None;
    }
    let Snapshot::File { bytes, .. } = root.read_personal_file(relative, false).ok()? else {
        return None;
    };
    if bytes.len() > limit {
        return None;
    }
    serde_json::from_slice(&bytes).ok()
}

fn interface(value: &serde_json::Value) -> Option<&serde_json::Value> {
    let field = if value
        .pointer("/extensions/com.openai/interface")
        .is_some_and(serde_json::Value::is_object)
    {
        "/extensions/com.openai/interface"
    } else {
        "/interface"
    };
    value.pointer(field)
}

// A description that names a file on someone's machine is not shown.
fn looks_like_path(word: &str) -> bool {
    let word = word.trim_start_matches(['(', '"', '\'', '`']);
    word.starts_with("~/")
        || word.starts_with("./")
        || word.starts_with("../")
        || word.contains('\\')
        || (word.len() > 2
            && word.as_bytes()[0].is_ascii_alphabetic()
            && word[1..].starts_with(":/"))
        || (word.starts_with('/') && word[1..].contains('/'))
}

fn safe_description(value: &str, max_bytes: usize) -> Option<String> {
    let line = value.lines().next()?.trim();
    if line.is_empty()
        || line.chars().any(char::is_control)
        || line.contains('<')
        || line.contains("://")
        // A Markdown link can hide a path from the word check.
        || line.contains("](")
        || line.split_whitespace().any(looks_like_path)
    {
        return None;
    }
    let spaced: String = line
        .chars()
        .map(|c| if c.is_ascii() { c } else { ' ' })
        .collect();
    if looks_secret(line) || looks_secret(&spaced) {
        return None;
    }
    let mut end = line.len().min(max_bytes);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    // A cut description ends at a word, marked with an ellipsis, never mid-word.
    let result = if end < line.len() {
        let cut = line[..end]
            .rfind(' ')
            .map_or(&line[..end], |space| &line[..space]);
        format!(
            "{}…",
            cut.trim_end_matches([' ', ',', '—', '.', '-', ';', ':'])
        )
    } else {
        line.to_owned()
    };
    (result != "…").then_some(result)
}

fn manifest_data(
    root: &FileRoot,
    path: &Path,
) -> Option<(serde_json::Value, Option<serde_json::Value>)> {
    let value = read_json(root, path, 64 * 1024)?;
    let interface = interface(&value).cloned();
    Some((value, interface))
}

fn manifest_description(
    manifest: &serde_json::Value,
    interface: Option<&serde_json::Value>,
) -> Option<String> {
    [
        interface.and_then(|value| value.get("shortDescription")),
        interface.and_then(|value| value.get("longDescription")),
        manifest.get("description"),
    ]
    .into_iter()
    .flatten()
    .filter_map(serde_json::Value::as_str)
    .find_map(|value| safe_description(value, 300))
}

fn manifest_connectors(
    manifest: &serde_json::Value,
    interface: &serde_json::Value,
) -> BTreeSet<String> {
    manifest
        .get("mcpServers")
        .and_then(serde_json::Value::as_object)
        .or_else(|| {
            interface
                .get("mcpServers")
                .and_then(serde_json::Value::as_object)
        })
        .into_iter()
        .flat_map(|servers| servers.keys())
        .filter(|name| is_safe_label(name))
        .cloned()
        .collect()
}

fn mcp_file_connectors(root: &FileRoot, path: &Path) -> BTreeSet<String> {
    read_json(root, &path.join(".mcp.json"), 64 * 1024)
        .as_ref()
        .map(|value| manifest_connectors(value, &serde_json::Value::Null))
        .unwrap_or_default()
}

fn skill_description(root: &FileRoot, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root.path()).ok()?;
    if root.file_stamp(relative).ok()??.1 > 64 * 1024 {
        return None;
    }
    let Snapshot::File { bytes, .. } = root.read_personal_file(relative, false).ok()? else {
        return None;
    };
    if bytes.len() > 64 * 1024 {
        return None;
    }
    let text = std::str::from_utf8(&bytes).ok()?;
    let description = wenlan_core::skill_registry::front_matter_field(text, "description")?;
    // Short enough to end at a word within two lines of a tile.
    safe_description(&description, 140)
}

// A manifest's own readable name may be in any language ("savoir · MCP 試接"):
// letters, digits, spaces and a few joining marks, with the same secret checks.
fn display_label(interface: &serde_json::Value) -> Option<String> {
    let title = interface.get("displayName")?.as_str()?.trim();
    let readable = title.len() <= MAX_LABEL_BYTES
        && title.chars().next().is_some_and(char::is_alphanumeric)
        && title
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '·' | '.' | '_' | '-' | '&' | '+'));
    // Letters of other scripts must not hide a key's edges from the credential check.
    let spaced: String = title
        .chars()
        .map(|c| if c.is_ascii() { c } else { ' ' })
        .collect();
    (readable && !looks_secret(title) && !looks_secret(&spaced)).then(|| title.to_owned())
}

fn scan_one_cache(
    cache: &PluginCache,
    budget: &mut usize,
    out: &mut BTreeSet<(String, String, String, Option<String>)>,
    metadata: &mut BTreeMap<(String, String, String), Metadata>,
) {
    if !cache.root.is_absolute() {
        return;
    }
    let settings = plugin_settings::enabled_plugins(cache);
    let Ok(root) = fs::canonicalize(&cache.root) else {
        return;
    };
    let cache = &PluginCache {
        tool: cache.tool,
        root,
    };
    let markets = child_directories(&cache.root, &cache.root, budget, false);
    if markets.is_empty() {
        return;
    }
    let root = FileRoot::open(&cache.root).ok();
    for (market, market_path) in markets {
        for (plugin, plugin_path) in child_directories(&cache.root, &market_path, budget, false) {
            let opaque = plugin.starts_with("app-") || plugin.starts_with("dev-");
            let mut meta = Metadata {
                enabled: settings.get(&format!("{plugin}@{market}")).copied(),
                ..Metadata::default()
            };
            let mut first_version = true;
            // The package graphic identifies the bundle, not its active version.
            'versions: for (_version, version_path) in
                child_directories(&cache.root, &plugin_path, budget, true)
                    .into_iter()
                    .rev()
            {
                let manifest = match cache.tool {
                    "codexcli" => ".codex-plugin/plugin.json",
                    "claudecode" => ".claude-plugin/plugin.json",
                    _ => continue,
                };
                let standard = version_path.join("plugin.json");
                let overlay = version_path.join(manifest);
                let portable = cache.tool == "codexcli"
                    && regular_file_without_symlink_ancestors(&cache.root, &standard);
                // Only the newest version describes the plugin; older versions may only fill in artwork.
                let newest = std::mem::replace(&mut first_version, false);
                if portable || regular_file_without_symlink_ancestors(&cache.root, &overlay) {
                    if let Some(root) = root.as_ref().filter(|_| {
                        newest || meta.icon.is_none() || (opaque && meta.label.is_none())
                    }) {
                        // Codex can hold a portable plugin.json beside its own overlay; either may carry the details.
                        let manifests: Vec<_> = [
                            portable.then_some(&standard),
                            regular_file_without_symlink_ancestors(&cache.root, &overlay)
                                .then_some(&overlay),
                        ]
                        .into_iter()
                        .flatten()
                        .filter_map(|path| manifest_data(root, path))
                        .collect();
                        let interface = manifests
                            .iter()
                            .find_map(|(_, interface)| interface.clone());
                        if newest {
                            meta.description = manifests.iter().find_map(|(manifest, own)| {
                                manifest_description(manifest, own.as_ref().or(interface.as_ref()))
                            });
                            for (manifest, own) in &manifests {
                                meta.connectors.extend(manifest_connectors(
                                    manifest,
                                    own.as_ref().unwrap_or(&serde_json::Value::Null),
                                ));
                            }
                        }
                        if let Some(interface) = interface {
                            if opaque && meta.label.is_none() {
                                meta.label = display_label(&interface);
                            }
                            if meta.icon.is_none() {
                                meta.icon = plugin_icons::icon_png(root, &version_path, &interface);
                            }
                        }
                        if meta.icon.is_none() && cache.tool == "claudecode" {
                            meta.icon = plugin_icons::package_mark(root, &version_path, &plugin);
                        }
                    }
                    out.insert((cache.tool.to_owned(), market.clone(), plugin.clone(), None));
                    if out.len() >= MAX_SKILLS {
                        break 'versions;
                    }
                }
                if newest {
                    if let Some(root) = root.as_ref() {
                        meta.connectors
                            .extend(mcp_file_connectors(root, &version_path));
                    }
                }
                let skills_dir = version_path.join("skills");
                for (name, skill_path) in child_directories(&cache.root, &skills_dir, budget, false)
                {
                    if !regular_file_without_symlink_ancestors(
                        &cache.root,
                        &skill_path.join("SKILL.md"),
                    ) {
                        continue;
                    }
                    if !meta.skills.contains_key(&name) {
                        if let Some(icon) = root
                            .as_ref()
                            .and_then(|root| plugin_icons::bundled(root, &skill_path))
                        {
                            meta.skills.insert(name.clone(), icon);
                        }
                    }
                    if let Some(description) = root
                        .as_ref()
                        .and_then(|root| skill_description(root, &skill_path.join("SKILL.md")))
                    {
                        meta.skill_descriptions
                            .entry(name.clone())
                            .or_insert(description);
                    }
                    out.insert((
                        cache.tool.to_owned(),
                        market.clone(),
                        plugin.clone(),
                        Some(name),
                    ));
                    if out.len() >= MAX_SKILLS {
                        break 'versions;
                    }
                }
            }
            metadata.insert((cache.tool.to_owned(), market.clone(), plugin), meta);
            if out.len() >= MAX_SKILLS {
                return;
            }
        }
    }
}

fn child_directories(
    root: &Path,
    parent: &Path,
    budget: &mut usize,
    version: bool,
) -> Vec<(String, PathBuf)> {
    if *budget == 0 || !real_directory_without_symlink_ancestors(root, parent) {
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
        if !(is_safe_label(&name) || (version && name.split('+').all(is_safe_label))) {
            continue;
        }
        let path = entry.path();
        if real_directory_without_symlink_ancestors(root, &path) {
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
    !looks_secret(value)
}

fn looks_secret(value: &str) -> bool {
    let lower = value.to_lowercase();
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
        return true;
    }
    wenlan_core::rulesync_personal::credentials::contains_credential_bytes(value.as_bytes())
}

fn real_directory_without_symlink_ancestors(root: &Path, path: &Path) -> bool {
    if !root.is_absolute() {
        return false;
    }
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut current = root.to_path_buf();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return false;
        };
        current.push(part);
        let Ok(metadata) = fs::symlink_metadata(&current) else {
            return false;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            return false;
        }
    }
    current.is_dir()
}

fn regular_file_without_symlink_ancestors(root: &Path, path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    if !real_directory_without_symlink_ancestors(root, parent) {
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
            "---\ndescription: A helpful skill\n---\nSECRET_MARKER in content must not be read",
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
        add_skill(&claude_cache, "acme", "wenlan", "0.23.3+codex", "brief");
        fs::create_dir_all(codex_cache.join("acme/empty/1")).unwrap();
        fs::write(codex_cache.join("acme/empty/1/plugin.json"), "{}").unwrap();
        fs::create_dir_all(codex_cache.join("acme/not-a-plugin/1")).unwrap();

        let roots = plugin_cache_roots(Some(&home), Some(&codex_home), Some(&claude_home));
        let found = scan_plugin_caches(&roots);
        assert_eq!(
            found,
            [
                PluginSkills {
                    tool: "claudecode".into(),
                    plugin: "wenlan".into(),
                    market: Some("acme".into()),
                    description: None,
                    display_name: None,
                    configured_enabled: None,
                    icon_png: None,
                    skill_icons: Default::default(),
                    skill_descriptions: BTreeMap::from([(
                        "brief".into(),
                        "A helpful skill".into()
                    )]),
                    connectors: vec![],
                    names: vec!["brief".into()],
                },
                PluginSkills {
                    tool: "claudecode".into(),
                    plugin: "writer@acme".into(),
                    market: Some("acme".into()),
                    description: None,
                    display_name: None,
                    configured_enabled: None,
                    icon_png: None,
                    skill_icons: Default::default(),
                    skill_descriptions: BTreeMap::from([(
                        "draft".into(),
                        "A helpful skill".into()
                    )]),
                    connectors: vec![],
                    names: vec!["draft".into()],
                },
                PluginSkills {
                    tool: "claudecode".into(),
                    plugin: "writer@other".into(),
                    market: Some("other".into()),
                    description: None,
                    display_name: None,
                    configured_enabled: None,
                    icon_png: None,
                    skill_icons: Default::default(),
                    skill_descriptions: BTreeMap::from([(
                        "draft".into(),
                        "A helpful skill".into()
                    )]),
                    connectors: vec![],
                    names: vec!["draft".into()],
                },
                PluginSkills {
                    tool: "codexcli".into(),
                    plugin: "empty".into(),
                    market: Some("acme".into()),
                    description: None,
                    display_name: None,
                    configured_enabled: None,
                    icon_png: None,
                    skill_icons: Default::default(),
                    skill_descriptions: Default::default(),
                    connectors: vec![],
                    names: vec![],
                },
                PluginSkills {
                    tool: "codexcli".into(),
                    plugin: "writer@acme".into(),
                    market: Some("acme".into()),
                    description: None,
                    display_name: None,
                    configured_enabled: None,
                    icon_png: None,
                    skill_icons: Default::default(),
                    skill_descriptions: BTreeMap::from([
                        ("draft".into(), "A helpful skill".into()),
                        ("outline".into(), "A helpful skill".into())
                    ]),
                    connectors: vec![],
                    names: vec!["draft".into(), "outline".into()],
                },
            ]
        );
    }

    #[test]
    fn connector_inventory_returns_only_safe_names_for_each_tool() {
        let (_temp, home) = canonical_tempdir();
        fs::create_dir_all(home.join(".codex")).unwrap();
        fs::write(home.join(".codex/config.toml"), "[mcp_servers.wenlan]\ncommand='wenlan-mcp'\n[mcp_servers.context7]\ncommand='fixture'\nenv={TOKEN='SECRET_MARKER'}\n[mcp_servers.zz_secret_marker]\ncommand='fixture'\n").unwrap();
        fs::write(home.join(".claude.json"), r#"{"mcpServers":{"context7":{"command":"fixture"},"local":{"url":"https://example.invalid/SECRET_MARKER"}}}"#).unwrap();
        let json = serde_json::to_value(scan_connectors(&home)).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                {"tool":"claudecode", "name":"context7"},
                {"tool":"claudecode", "name":"local"},
                {"tool":"codexcli", "name":"context7"},
                {"tool":"codexcli", "name":"wenlan"}
            ])
        );
        assert!(!json.to_string().contains("SECRET_MARKER"));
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
    fn settings_match_the_source_market_and_are_distinct_from_cache_presence() {
        let (_temp, root) = canonical_tempdir();
        let cache = root.join("plugins/cache");
        for market in ["first", "second", "third"] {
            add_skill(&cache, market, "writer", "1", "compose");
        }
        fs::write(
            root.join("config.toml"),
            r#"
[plugins."writer@first"]
enabled = true
[plugins."writer@second"]
enabled = false
"#,
        )
        .unwrap();
        let rows = serde_json::to_value(scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache,
        }]))
        .unwrap();
        assert_eq!(rows[0]["configuredEnabled"], true);
        assert_eq!(rows[1]["configuredEnabled"], false);
        assert!(rows[2].get("configuredEnabled").is_none());
    }

    #[test]
    fn local_logos_survive_unrelated_extensions_and_undeclared_package_art() {
        let (_temp, home) = canonical_tempdir();
        let roots = plugin_cache_roots(Some(&home), None, None);
        for root in &roots {
            let plugin = if root.tool == "codexcli" {
                "app-0123456789abcdef0123456789abcdef"
            } else {
                "atlas"
            };
            let package = root.root.join("market").join(plugin).join("1");
            fs::create_dir_all(package.join("assets")).unwrap();
            let icon = if root.tool == "codexcli" {
                fs::write(package.join("plugin.json"), "{}").unwrap();
                fs::create_dir_all(package.join(".codex-plugin")).unwrap();
                fs::write(
                    package.join(".codex-plugin/plugin.json"),
                    r#"{"description":"Overlay description","mcpServers":{"overlay":{"command":"x"}},"interface":{"displayName":"Overlay Label","logo":"./assets/brand.png"}}"#,
                )
                .unwrap();
                "brand.png"
            } else {
                fs::create_dir_all(package.join(".claude-plugin")).unwrap();
                fs::write(package.join(".claude-plugin/plugin.json"), "{}").unwrap();
                "Atlas.png"
            };
            image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255]))
                .save(package.join("assets").join(icon))
                .unwrap();
        }
        let rows = scan_plugin_caches(&roots);
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert!(
                row.icon_png.is_some(),
                "missing local logo for {}",
                row.tool
            );
            if row.tool == "codexcli" {
                assert_eq!(row.display_name.as_deref(), Some("Overlay Label"));
                assert_eq!(row.description.as_deref(), Some("Overlay description"));
                assert_eq!(row.connectors, vec!["overlay"]);
            }
        }
        let codex_package = roots[0]
            .root
            .join("market/app-0123456789abcdef0123456789abcdef/1");
        fs::write(
            codex_package.join("plugin.json"),
            r#"{"description":"Standard description","mcpServers":{"standard":{"command":"x"}}}"#,
        )
        .unwrap();
        let rows = scan_plugin_caches(&roots);
        let codex = rows.iter().find(|row| row.tool == "codexcli").unwrap();
        assert_eq!(codex.description.as_deref(), Some("Standard description"));
        assert_eq!(codex.connectors, vec!["overlay", "standard"]);
    }

    #[test]
    fn opaque_plugins_show_only_the_safe_manifest_label() {
        let (_temp, root) = canonical_tempdir();
        let cache = root.join("cache");
        let package = cache.join("acme/app-0123456789abcdef0123456789abcdef/1/.codex-plugin");
        fs::create_dir_all(&package).unwrap();
        let scan = || {
            serde_json::to_value(scan_plugin_caches(&[PluginCache {
                tool: "codexcli",
                root: cache.clone(),
            }]))
            .unwrap()
        };
        fs::write(package.join("plugin.json"), r#"{"interface":{"displayName":"City Guide","description":"SECRET_MARKER"},"env":{"x":"SECRET_MARKER"}}"#).unwrap();
        let result = scan();
        assert_eq!(result[0]["displayName"], "City Guide");
        assert!(!result.to_string().contains("SECRET_MARKER"));
        fs::write(
            package.join("plugin.json"),
            r#"{"interface":{"displayName":"SECRET_MARKER"}}"#,
        )
        .unwrap();
        assert!(scan()[0].get("displayName").is_none());
        fs::write(
            package.join("plugin.json"),
            r#"{"interface":{"displayName":"savoir · MCP 試接"}}"#,
        )
        .unwrap();
        assert_eq!(scan()[0]["displayName"], "savoir · MCP 試接");
        for unsafe_name in [
            "https://example.com",
            "<b>x</b>",
            "My Token box",
            "試接sk-abcdefghijklmnopqrstuvwxyz",
        ] {
            fs::write(
                package.join("plugin.json"),
                serde_json::json!({"interface": {"displayName": unsafe_name}}).to_string(),
            )
            .unwrap();
            assert!(scan()[0].get("displayName").is_none(), "{unsafe_name}");
        }
    }

    #[test]
    fn a_long_description_is_cut_at_a_word() {
        assert_eq!(
            safe_description("Build and deploy web apps", 12).as_deref(),
            Some("Build and…")
        );
        assert_eq!(safe_description("Short", 12).as_deref(), Some("Short"));
    }

    #[test]
    fn a_description_naming_a_local_file_is_not_shown() {
        for text in [
            "Reads /Users/alice/notes.md",
            "Uses ~/notes",
            "Opens C:\\Users\\a",
            "See C:/Users/a.md",
            "Run ./private.md",
            "See [x](C:/Users/alice/a.md)",
        ] {
            assert_eq!(safe_description(text, 200), None, "{text}");
        }
        assert!(safe_description("Node.js/Bun runtimes, @vercel/otel and /plugin", 200).is_some());
    }

    #[test]
    fn manifest_description_drops_key_shaped_text() {
        let (_temp, root) = canonical_tempdir();
        let cache = root.join("cache");
        let manifest = cache.join("acme/writer/1/plugin.json");
        fs::create_dir_all(manifest.parent().unwrap()).unwrap();
        fs::write(&manifest, r#"{"interface":{"displayName":"Writer"},"description":"API_KEY=sk-abcdefghijklmnopqrstuvwxyz"}"#).unwrap();
        let rows = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache.clone(),
        }]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].description, None);
    }

    #[test]
    fn plugin_skill_front_matter_and_mcp_names_are_returned_without_skill_body() {
        let (_temp, root) = canonical_tempdir();
        let cache = root.join("cache");
        let version = cache.join("acme/writer/1");
        fs::create_dir_all(version.join("skills/outline")).unwrap();
        fs::write(
            version.join("plugin.json"),
            r#"{"description":"A useful writing plugin","mcpServers":{"declared":{"command":"x"},"bad name":{"command":"x"}}}"#,
        )
        .unwrap();
        fs::write(version.join(".mcp.json"), r#"{"mcpServers":{"search":{"command":"x"},"bad name":{"command":"x"},"safe_api":{"command":"x"}}}"#).unwrap();
        fs::write(
            version.join("skills/outline/SKILL.md"),
            "---\ndescription: Plan a clear outline\n---\nSECRET_MARKER body must remain private",
        )
        .unwrap();
        let rows = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache.clone(),
        }]);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].description.as_deref(),
            Some("A useful writing plugin")
        );
        assert_eq!(
            rows[0]
                .skill_descriptions
                .get("outline")
                .map(String::as_str),
            Some("Plan a clear outline")
        );
        assert_eq!(rows[0].connectors, vec!["declared", "safe_api", "search"]);
        let json = serde_json::to_string(&rows).unwrap();
        assert!(!json.contains("SECRET_MARKER"), "{json}");

        fs::remove_file(version.join("plugin.json")).unwrap();
        let rows = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache,
        }]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].connectors, vec!["safe_api", "search"]);
    }

    #[test]
    fn only_a_person_without_an_agent_name_gets_plugin_scan_results() {
        let called = Cell::new(false);
        let unmarked = HeaderMap::new();
        assert!(scan_if_person(&unmarked, || {
            called.set(true);
            Vec::<PluginSkills>::new()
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
            Vec::<PluginSkills>::new()
        })
        .is_none());
        assert!(!called.get());

        let mut person = HeaderMap::new();
        person.insert(
            wenlan_types::requests::CALLER_HEADER,
            HeaderValue::from_static(wenlan_types::requests::PERSON_CALLER_VALUE),
        );
        assert!(scan_if_person(&person, Vec::<PluginSkills>::new).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_cache_parent_is_allowed_but_skill_directories_are_skipped() {
        use std::os::unix::fs::symlink;

        let (_temp, root) = canonical_tempdir();
        let real_home = root.join("real-home");
        let cache = real_home.join(".codex/plugins/cache");
        add_skill(&cache, "acme", "writer", "1", "real");
        let linked_home = root.join("linked-home");
        symlink(&real_home, &linked_home).unwrap();
        let linked_cache = linked_home.join(".codex/plugins/cache");
        let found = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: linked_cache,
        }]);
        assert_eq!(found[0].names, ["real"]);

        let opaque = "app-0123456789abcdef01234567";
        add_skill(&cache, "acme", opaque, "1", "search");
        fs::write(
            cache.join(format!("acme/{opaque}/1/plugin.json")),
            r#"{"interface":{"displayName":"Exa"}}"#,
        )
        .unwrap();
        let linked_root = root.join("linked-cache");
        symlink(&cache, &linked_root).unwrap();
        let found = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: linked_root,
        }]);
        assert_eq!(
            found
                .iter()
                .find(|row| row.plugin == opaque)
                .unwrap()
                .display_name
                .as_deref(),
            Some("Exa")
        );

        let external = root.join("external");
        add_skill(&external, "acme", "writer", "1", "external");
        let skill_link = cache.join("acme/writer/1/skills/linked");
        symlink(external.join("acme/writer/1/skills/external"), &skill_link).unwrap();
        let found = scan_plugin_caches(&[PluginCache {
            tool: "codexcli",
            root: cache,
        }]);
        assert_eq!(
            found
                .iter()
                .find(|row| row.plugin == "writer")
                .unwrap()
                .names,
            ["real"]
        );
    }
}
