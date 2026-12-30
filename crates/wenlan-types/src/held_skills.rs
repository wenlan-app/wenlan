// SPDX-License-Identifier: Apache-2.0
//! Read-only view of every skill the person holds, for an AI tool that reads
//! a skill when a task needs it (`read_skill`). Three stores feed it: the
//! adopted personal setup, skills the person saved and accepted, and skills
//! installed from the registry that passed their checks.

use serde::{Deserialize, Serialize};

/// Longest file, in bytes, whose text a read returns. A longer file is
/// listed by name with `readable: false`.
pub const HELD_SKILL_MAX_FILE_BYTES: usize = 64 * 1024;

/// Where the person keeps the skill. When two stores hold the same name,
/// the personal setup wins, then the saved skills, then the registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldSkillStore {
    /// Taken in from the person's AI tool folders.
    Personal,
    /// Saved through `save_skill` or the app and accepted by the person.
    Saved,
    /// Installed from skills.sh or another source, checks passed.
    Registry,
    /// Shipped with Wenlan and listed only for the owner's web connection.
    Builtin,
}

/// Who put a skill in the person's set, when that is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SkillSetBy {
    /// The person added it in this AI tool (Wenlan's tool id), where Wenlan
    /// first found it.
    PersonInTool {
        tool: String,
        /// The other AI tools that held it too when Wenlan brought it in. A
        /// client from before this field shows only `tool`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<String>,
    },
    /// Saved in Wenlan: by the person, or by the AI tool named in `by`.
    Saved {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
    },
    /// Installed from this source (for example `owner/repo`).
    Installed { source: String },
    /// One of Wenlan's own skills.
    Wenlan,
}

/// Where the skill is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeldSkillScope {
    /// Every AI tool and every Space.
    Every,
    /// Only these AI tools (Wenlan's tool ids).
    Tools { tools: Vec<String> },
    /// Only while working in this Space.
    Space { name: String },
}

/// One file in a skill folder, by its path relative to that folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillFileEntry {
    pub path: String,
    /// Whether `read_skill` returns this file's text: UTF-8 text, at most
    /// [`HELD_SKILL_MAX_FILE_BYTES`], and not a file that can run.
    pub readable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillSummary {
    pub name: String,
    /// The front matter `description`, on one line.
    pub description: Option<String>,
    pub store: HeldSkillStore,
    pub scope: HeldSkillScope,
    pub files: Vec<HeldSkillFileEntry>,
    #[serde(default)]
    pub version: String,
    /// The last web-app suggestion for this skill and what became of it.
    #[serde(default)]
    pub last_suggestion: Option<crate::personal_rules::WebSuggestionState>,
    /// The managed tools (Wenlan's tool ids) whose skills folder holds this
    /// skill on disk now, which can differ from `scope`. Only for the app's
    /// Skills page: absent for a Space's skill, without a setup, and in what
    /// an AI tool reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered: Option<Vec<String>>,
    /// Whether every enabled personal target has this skill on disk. This is
    /// derived from `delivered`, never from the saved scope alone.
    #[serde(default)]
    pub shared: bool,
    /// Why a personal skill is still limited to one or more tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// An adopted copy left by an earlier Wenlan.
    #[serde(
        rename = "oldCopy",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub old_copy: bool,
    /// A tool-only choice can be remembered when Undo returns the skill there.
    #[serde(
        rename = "onlyToolId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub only_tool_id: Option<String>,
    #[serde(rename = "onlyTool", default, skip_serializing_if = "Option::is_none")]
    pub only_tool: Option<String>,
    /// An installed skill no tool gets: its safety check did not pass, or
    /// its stored files cannot be read whole. Listed by name (with `reason`)
    /// so every list counts it, but its files are not listed, and it is not
    /// read or shared with a team.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld: bool,
    /// Every enabled tool (Wenlan's tool ids) that lacks this skill, when
    /// the person removed it from some tool by hand or left it out there.
    /// Use in all tools (`wenlan skills share`) puts it in all of them.
    #[serde(rename = "leftOut", default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// Who put it in the person's set; absent when that is not known.
    #[serde(rename = "setBy", default, skip_serializing_if = "Option::is_none")]
    pub set_by: Option<SkillSetBy>,
}

/// `GET /api/rules/personal/skills`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillsList {
    pub skills: Vec<HeldSkillSummary>,
    /// The tools Wenlan manages (Wenlan's tool ids): a skill `delivered` to
    /// all of them is in every AI tool. Empty without a setup and in what an
    /// AI tool reads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// Number of skills delivered to every enabled personal target.
    #[serde(rename = "sharedCount", default)]
    pub shared_count: usize,
    /// Skills automatically shared during this request, for the app's done
    /// notice with Undo and Keep-only actions.
    #[serde(rename = "autoShared", default, skip_serializing_if = "Vec::is_empty")]
    pub auto_shared: Vec<HeldSkillsAutoShare>,
    /// Skills found in an AI tool's folder that Wenlan does not hold yet,
    /// each once by name. With `skills`, these are "your skills": the CLI,
    /// the AI tools and the Skills page list and count the same names.
    #[serde(rename = "notHeld", default, skip_serializing_if = "Vec::is_empty")]
    pub not_held: Vec<NotHeldSkill>,
    /// Names found in cached plugins for the person's local tools. Present
    /// only when the authenticated person reads the local skills list.
    #[serde(
        rename = "pluginSkills",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub plugin_skills: Option<Vec<PluginSkills>>,
    /// Thumbnails of held skills for the local person only.
    #[serde(
        rename = "skillIcons",
        default,
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub skill_icons: std::collections::BTreeMap<String, String>,
    /// Safe local MCP configuration names, for the person only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connectors: Option<Vec<LocalConnector>>,
}

/// A configured local MCP server name; this does not indicate connection status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalConnector {
    pub tool: String,
    pub name: String,
}

/// Cached skill folder names found under one plugin for one local tool.
/// These are cache files, not evidence that the plugin or skill is enabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginSkills {
    pub tool: String,
    /// The plugin name, qualified with `@market` when multiple markets have
    /// a plugin with the same name in another observed market.
    pub plugin: String,
    /// The catalog the cached package came from, a folder name in the host's cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub market: Option<String>,
    /// Safe, one-line description from the plugin manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The validated display label of an opaque app id. Never a package identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// Explicit setting in the host's user config. Never inferred from a cache hit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_enabled: Option<bool>,
    /// Sanitized, local PNG thumbnail, base64 without any URI or path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon_png: Option<String>,
    /// Per-skill artwork declared by this package, keyed by skill name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skill_icons: std::collections::BTreeMap<String, String>,
    /// Safe one-line descriptions from bundled skill front matter.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skill_descriptions: std::collections::BTreeMap<String, String>,
    /// Safe connector names declared by this plugin.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connectors: Vec<String>,
    pub names: Vec<String>,
}

/// A skill an AI tool has in its own folder that Wenlan does not hold yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotHeldSkill {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Every tool whose folder holds a copy (Wenlan's tool ids), in the
    /// order they were found; empty when no tool is known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// A copy is larger than Wenlan takes in, or too long to show in full, so it
    /// stays in its tool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
    /// The tools whose copy is too large, when `too_large` and known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub too_large_in: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeldSkillsAutoShare {
    pub name: String,
    pub tools: Vec<String>,
    pub only_tool_id: String,
    pub only_tool: String,
    pub complete: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `POST /api/rules/personal/skills/read`. Without `file`, the skill's
/// `SKILL.md` is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeldSkillReadRequest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillRead {
    pub name: String,
    pub description: Option<String>,
    pub store: HeldSkillStore,
    pub scope: HeldSkillScope,
    /// The path that was read, relative to the skill folder.
    pub file: String,
    pub text: String,
    /// Every file in the skill, the one read included.
    pub files: Vec<HeldSkillFileEntry>,
    #[serde(default)]
    pub version: String,
    /// The last web-app suggestion for this skill and what became of it.
    #[serde(default)]
    pub last_suggestion: Option<crate::personal_rules::WebSuggestionState>,
    /// Set-aside suggestions visible only to the local person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_aside: Option<HeldSkillSetAside>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSkillSetAside {
    pub count: usize,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<crate::rulesync_skill::SkillProposal>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_skill_19_held_list_new_fields_match_the_skills_page_wire_names() {
        let mut list = HeldSkillsList {
            skills: vec![HeldSkillSummary {
                name: "review".into(),
                description: None,
                store: HeldSkillStore::Personal,
                scope: HeldSkillScope::Tools {
                    tools: vec!["musecode".into()],
                },
                files: vec![],
                version: String::new(),
                last_suggestion: None,
                delivered: Some(vec!["musecode".into()]),
                shared: false,
                reason: Some("You chose to keep this skill only in Muse Code.".into()),
                only_tool_id: Some("musecode".into()),
                only_tool: Some("Muse Code".into()),
                old_copy: true,
                withheld: false,
                left_out: Vec::new(),
                set_by: None,
            }],
            tools: vec!["musecode".into(), "codexcli".into()],
            shared_count: 0,
            auto_shared: vec![HeldSkillsAutoShare {
                name: "review".into(),
                tools: vec!["Muse Code".into(), "Codex".into()],
                only_tool_id: "musecode".into(),
                only_tool: "Muse Code".into(),
                complete: true,
                reason: None,
            }],
            not_held: vec![],
            plugin_skills: None,
            skill_icons: Default::default(),
            connectors: None,
        };
        let json = serde_json::to_value(&list).unwrap();
        assert_eq!(json["sharedCount"], 0);
        assert_eq!(json["autoShared"][0]["onlyToolId"], "musecode");
        assert_eq!(json["skills"][0]["onlyTool"], "Muse Code");
        assert_eq!(json["skills"][0]["oldCopy"], true);
        assert!(json.get("shared_count").is_none());
        assert!(json.get("pluginSkills").is_none());
        assert!(json.get("connectors").is_none());

        list.plugin_skills = Some(vec![PluginSkills {
            tool: "codexcli".into(),
            plugin: "writer@market".into(),
            market: None,
            description: None,
            display_name: None,
            configured_enabled: Some(false),
            icon_png: Some("thumbnail".into()),
            skill_icons: Default::default(),
            skill_descriptions: Default::default(),
            connectors: vec![],
            names: vec!["draft".into()],
        }]);
        list.connectors = Some(vec![LocalConnector {
            tool: "codexcli".into(),
            name: "wenlan".into(),
        }]);
        let json = serde_json::to_value(&list).unwrap();
        assert_eq!(json["connectors"][0]["name"], "wenlan");
        assert_eq!(json["pluginSkills"][0]["tool"], "codexcli");
        assert_eq!(json["pluginSkills"][0]["configuredEnabled"], false);
        assert_eq!(json["pluginSkills"][0]["iconPng"], "thumbnail");
        assert_eq!(json["pluginSkills"][0]["plugin"], "writer@market");
        assert_eq!(json["pluginSkills"][0]["names"][0], "draft");

        let old = serde_json::json!({
            "skills": [], "tools": [], "sharedCount": 0,
            "autoShared": [], "notHeld": []
        });
        assert!(serde_json::from_value::<HeldSkillsList>(old)
            .unwrap()
            .plugin_skills
            .is_none());
    }
}
