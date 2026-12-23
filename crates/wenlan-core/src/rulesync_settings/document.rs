// SPDX-License-Identifier: Apache-2.0
//! In-memory edits to a single native settings entry. The setup writer owns disk I/O.

use std::{ops::Range, sync::LazyLock};

use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde_json::{Map, Value};
use toml_edit::{DocumentMut, ImDocument, Item};

use super::parse_jsonc_value;
use crate::rulesync_personal::line_changes;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part<'a> {
    Key(&'a str),
    Index(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Json,
    Toml,
    CommandRules,
}

pub(super) struct Edit {
    pub(super) bytes: Vec<u8>,
    pub(super) json_insertion: Option<JsonInsertion>,
}

/// The bytes the JSON editor inserted, in the edited document. An added
/// separator can precede existing whitespace between the two insertions.
pub(super) struct JsonInsertion {
    pub(super) addition: Range<usize>,
    pub(super) comma: Option<usize>,
}

pub(super) fn read(format: Format, bytes: &[u8]) -> Result<Value> {
    let value = match format {
        Format::Json => parse_jsonc_value(bytes)?,
        Format::Toml => {
            let text = std::str::from_utf8(bytes).context("settings are not UTF-8")?;
            let doc = text
                .parse::<toml::Table>()
                .map_err(|_| anyhow::anyhow!("invalid TOML settings"))?;
            serde_json::to_value(doc)?
        }
        Format::CommandRules => Value::Object(Map::from_iter([(
            "rules".into(),
            Value::Array(
                command_rules(bytes)?
                    .into_iter()
                    .map(|(_, value)| value)
                    .collect(),
            ),
        )])),
    };
    ensure!(value.is_object(), "settings must be an object");
    Ok(value)
}

pub(super) fn edit(format: Format, bytes: &[u8], path: &[Part<'_>], value: Value) -> Result<Edit> {
    let bytes = match format {
        Format::Json => {
            let tree = json_tree(bytes)?;
            let mut next = bytes.to_vec();
            let json_insertion = tree.edit(&mut next, path, value, 0)?;
            return Ok(Edit {
                bytes: next,
                json_insertion,
            });
        }
        Format::Toml => {
            let text = std::str::from_utf8(bytes)?;
            let mut doc = text
                .parse::<DocumentMut>()
                .map_err(|_| anyhow::anyhow!("invalid TOML settings"))?;
            let native = match toml::Value::try_from(value) {
                Ok(value) => native_value(value),
                Err(_) => bail!("the settings entry cannot be expressed in TOML"),
            };
            edit_toml(doc.as_item_mut(), path, native)?;
            keep_toml_line_endings(text, doc.to_string())?.into_bytes()
        }
        Format::CommandRules => {
            let [Part::Key("rules"), Part::Index(index)] = path else {
                bail!("invalid command rule location");
            };
            let rules = command_rules(bytes)?;
            let line = command_rule_text(&value)?;
            let mut next = bytes.to_vec();
            if let Some((span, _)) = rules.get(*index) {
                next.splice(span.clone(), line.bytes());
            } else {
                ensure!(*index == rules.len(), "invalid command rule position");
                if !next.is_empty() && !next.ends_with(b"\n") {
                    next.push(b'\n');
                }
                next.extend_from_slice(line.as_bytes());
                next.push(b'\n');
            }
            next
        }
    };
    Ok(Edit {
        bytes,
        json_insertion: None,
    })
}

/// Undo `edit`'s insertion of one named member at `path`, from its layout
/// alone: the member, the separators that insertion added and, when that
/// insertion created its parent as well, the parent. A member whose layout
/// differs from what `edit` writes is refused.
pub(super) fn remove(format: Format, bytes: &[u8], path: &[&str]) -> Result<Vec<u8>> {
    match format {
        Format::Json => remove_json(&json_tree(bytes)?, bytes, path),
        Format::Toml => {
            let text = std::str::from_utf8(bytes)?;
            let mut doc = text
                .parse::<DocumentMut>()
                .map_err(|_| anyhow::anyhow!("invalid TOML settings"))?;
            remove_toml(doc.as_item_mut(), path)?;
            Ok(keep_toml_line_endings(text, doc.to_string())?.into_bytes())
        }
        Format::CommandRules => bail!("command rules have no named entries"),
    }
}

/// Remove the member at `path`. A parent `edit` created as an inline table
/// goes with its last member, and a table header `edit` made explicit by
/// adding a value under it becomes implicit again.
fn remove_toml(item: &mut Item, path: &[&str]) -> Result<bool> {
    let (first, rest) = path.split_first().context("missing settings path")?;
    let table = item
        .as_table_like_mut()
        .context("settings parent is not a table")?;
    if rest.is_empty() {
        table
            .remove(first)
            .context("the settings entry is missing")?;
    } else {
        let child = table
            .get_mut(first)
            .context("the settings parent is missing")?;
        if remove_toml(child, rest)? {
            table.remove(first);
        }
    }
    match item {
        Item::Value(toml_edit::Value::InlineTable(table)) => Ok(table.is_empty()),
        Item::Table(table) => {
            if !table.iter().any(|(_, child)| child.is_value()) {
                table.set_implicit(true);
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

/// Whether `bytes`, one entry's native text, holds `value` in any layout.
pub(super) fn same_value(format: Format, bytes: &[u8], value: &Value) -> bool {
    match format {
        Format::Json => parse_jsonc_value(bytes).is_ok_and(|other| other == *value),
        Format::Toml => std::str::from_utf8(bytes).is_ok_and(|text| {
            read(format, format!("entry = {text}").as_bytes())
                .is_ok_and(|other| other.get("entry") == Some(value))
        }),
        Format::CommandRules => false,
    }
}

/// Remove the member at `path` whatever the layout around it, for a file its
/// tool or the person rewrote. A comment beside the member is refused.
pub(super) fn remove_rewritten(format: Format, bytes: &[u8], path: &[&str]) -> Result<Vec<u8>> {
    if format != Format::Json {
        let next = remove(format, bytes, path)?;
        // The TOML writer drops comments attached to what it removes.
        let marks = |bytes: &[u8]| bytes.iter().filter(|byte| **byte == b'#').count();
        ensure!(marks(&next) == marks(bytes), "the entry layout changed");
        return Ok(next);
    }
    let (name, parents) = path.split_last().context("missing settings path")?;
    let parts = parents.iter().map(|key| Part::Key(key)).collect::<Vec<_>>();
    let tree = json_tree(bytes)?;
    let parent = tree
        .node_at(&parts)
        .context("the settings parent is missing")?;
    let Items::Object(members) = &parent.items else {
        bail!("settings parent has a different shape");
    };
    let index = members
        .iter()
        .position(|(key, _)| key == name)
        .context("the settings entry is missing")?;
    let value = &members[index].1.span;
    let close = parent.span.end - 1;
    let previous = index.checked_sub(1).map(|index| members[index].1.span.end);
    let before = previous.unwrap_or(parent.span.start + 1);
    let after = members
        .get(index + 1)
        .map_or(close, |(_, next)| next.span.start);
    let key = serde_json::to_string(name)?;
    // Only the member's own name and separators may stand around its value.
    let lead = std::str::from_utf8(&bytes[before..value.start])?.trim_start();
    let lead = if previous.is_some() {
        lead.strip_prefix(',').map(str::trim_start)
    } else {
        Some(lead)
    };
    let own = lead
        .and_then(|text| text.strip_prefix(&key))
        .and_then(|text| text.trim().strip_prefix(':'))
        .is_some_and(str::is_empty);
    let trail = std::str::from_utf8(&bytes[value.end..after])?;
    let end = match (members.get(index + 1), previous) {
        // The comma before goes with it; what follows stays.
        (_, Some(_)) => value.end,
        (None, None) if trail.trim().is_empty() => close,
        (Some(_), None) if trail.trim_start().starts_with(',') => {
            value.end + trail.find(',').unwrap_or_default() + 1
        }
        _ => bail!("the entry layout changed"),
    };
    ensure!(own, "the entry layout changed");
    let mut next = bytes.to_vec();
    next.drain(before..end);
    Ok(next)
}

fn remove_json(tree: &Node, bytes: &[u8], path: &[&str]) -> Result<Vec<u8>> {
    let (name, parents) = path.split_last().context("missing settings path")?;
    let parts = parents.iter().map(|key| Part::Key(key)).collect::<Vec<_>>();
    let parent = tree
        .node_at(&parts)
        .context("the settings parent is missing")?;
    let Items::Object(members) = &parent.items else {
        bail!("settings parent has a different shape");
    };
    let index = members
        .iter()
        .position(|(key, _)| key == name)
        .context("the settings entry is missing")?;
    let value = &members[index].1.span;
    let depth = parents.len();
    let indent = "  ".repeat(depth + 1);
    let outer = "  ".repeat(depth);
    let key = serde_json::to_string(name)?;
    let lead = format!("\n{indent}{key}: ");
    if !bytes[..value.start].ends_with(lead.as_bytes()) {
        // A parent created by the same insertion holds only this member,
        // written compactly.
        let compact = [b"{", key.as_bytes(), b":", &bytes[value.clone()], b"}"].concat();
        ensure!(
            members.len() == 1 && !parents.is_empty() && bytes[parent.span.clone()] == compact,
            "the entry layout changed"
        );
        return remove_json(tree, bytes, parents);
    }
    let start = value.start - lead.len();
    let mut next = bytes.to_vec();
    if index + 1 == members.len() {
        let close = parent.span.end - 1;
        ensure!(
            bytes[value.end..close] == *format!("\n{outer}").as_bytes(),
            "the entry layout changed"
        );
        next.drain(start..close);
        if let Some((_, previous)) = index.checked_sub(1).map(|index| &members[index]) {
            ensure!(
                next.get(previous.span.end) == Some(&b','),
                "the entry layout changed"
            );
            next.remove(previous.span.end);
        }
    } else {
        // A later insertion added a comma after this member and kept the
        // closing layout this member's insertion wrote.
        let between = format!(",\n{outer}\n{indent}");
        ensure!(
            bytes[value.end..].starts_with(between.as_bytes()),
            "the entry layout changed"
        );
        next.drain(start..value.end + 2 + outer.len());
    }
    Ok(next)
}

// toml_edit's encoder normalizes CRLF even in untouched decoration.
// Apply its changes to the original lines and keep their individual endings.
fn keep_toml_line_endings(original: &str, rendered: String) -> Result<String> {
    if !original.contains("\r\n") {
        return Ok(rendered);
    }
    let normalized = original.replace("\r\n", "\n");
    let lines: Vec<_> = original.split_inclusive('\n').collect();
    let mut next = String::new();
    let mut at = 0;
    for change in line_changes(&normalized, &rendered)? {
        next.extend(lines[at..change.start].iter().copied());
        let old_end = change.start + change.removed.len();
        let boundary = lines
            .get(change.start)
            .or_else(|| lines.last())
            .copied()
            .unwrap_or_default();
        for (i, line) in change.added.iter().enumerate() {
            let original_line = lines[change.start..old_end]
                .get(i)
                .copied()
                .unwrap_or(boundary);
            if let Some(content) = line
                .strip_suffix('\n')
                .filter(|_| original_line.ends_with("\r\n"))
            {
                next.push_str(content);
                next.push_str("\r\n");
            } else {
                next.push_str(line);
            }
        }
        at = old_end;
    }
    next.extend(lines[at..].iter().copied());
    Ok(next)
}

pub(super) fn entry_span(format: Format, bytes: &[u8], path: &[Part<'_>]) -> Result<Range<usize>> {
    let span = match format {
        Format::Json => json_tree(bytes)?
            .node_at(path)
            .map(|node| node.span.clone()),
        Format::Toml => {
            let doc = ImDocument::parse(std::str::from_utf8(bytes)?)
                .map_err(|_| anyhow::anyhow!("invalid TOML settings"))?;
            toml_span(doc.as_item(), path)
        }
        Format::CommandRules => None,
    };
    span.context("the native setting has no contiguous editable span")
}

fn toml_span(item: &Item, path: &[Part<'_>]) -> Option<Range<usize>> {
    // Child tables may be declared later with unrelated tables in between.
    // Require a contiguous table before treating it as an owned fragment.
    let table_span = |table: &toml_edit::Table| {
        table
            .iter()
            .all(|(_, item)| item.is_value())
            .then(|| table.span())
            .flatten()
    };
    match path {
        [] if item.is_table() => table_span(item.as_table()?),
        [] => item.as_value()?.span(),
        [Part::Key(key), rest @ ..] => toml_span(item.as_table_like()?.get(key)?, rest),
        [Part::Index(index)] if item.is_array_of_tables() => {
            table_span(item.as_array_of_tables()?.get(*index)?)
        }
        [Part::Index(index)] => item.as_array()?.get(*index)?.span(),
        _ => None,
    }
}

fn json_tree(bytes: &[u8]) -> Result<Node> {
    let at = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        3
    } else {
        0
    };
    Scanner { bytes, at }.node()
}

pub(super) fn object_order(bytes: &[u8], path: &[&str]) -> Result<Vec<Vec<String>>> {
    let tree = json_tree(bytes)?;
    let node = path.iter().try_fold(&tree, |parent, key| {
        let Items::Object(items) = &parent.items else {
            bail!("expected an ordered settings object");
        };
        items
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, child)| child)
            .context("missing ordered settings object")
    })?;
    let mut order = Vec::new();
    node.object_order(&mut Vec::new(), &mut order);
    Ok(order)
}

fn native_value(value: toml::Value) -> toml_edit::Value {
    use toml::Value::*;
    match value {
        String(value) => value.into(),
        Integer(value) => value.into(),
        Float(value) => value.into(),
        Boolean(value) => value.into(),
        Datetime(value) => value.into(),
        Array(values) => toml_edit::Value::Array(values.into_iter().map(native_value).collect()),
        Table(values) => toml_edit::Value::InlineTable(
            values
                .into_iter()
                .map(|(key, value)| (key, native_value(value)))
                .collect(),
        ),
    }
}

fn edit_toml(item: &mut Item, path: &[Part<'_>], value: toml_edit::Value) -> Result<()> {
    let Some((first, rest)) = path.split_first() else {
        let old = item.as_value_mut().context("expected a TOML value")?;
        let mut value = value;
        *value.decor_mut() = old.decor().clone();
        *old = value;
        return Ok(());
    };
    match first {
        Part::Key(key) => {
            let in_section = item.is_table();
            let table = item
                .as_table_like_mut()
                .context("settings parent is not a table")?;
            if let Some(child) = table.get_mut(key) {
                if rest.is_empty() && child.is_table() {
                    let toml_edit::Value::InlineTable(replacement) = value else {
                        bail!("expected a TOML table");
                    };
                    let child_table = child.as_table_mut().context("expected a table")?;
                    return replace_table(child_table, &replacement);
                }
                return edit_toml(child, rest, value);
            }
            let child = if rest.is_empty() {
                Item::Value(value)
            } else if in_section && matches!(rest, [Part::Key(_)]) {
                // A one-line table would make a `[section.name]` the person
                // or the tool adds later invalid TOML.
                let mut new = Item::Table(toml_edit::Table::new());
                edit_toml(&mut new, rest, value)?;
                new
            } else {
                let mut new = Item::Value(match rest[0] {
                    Part::Key(_) => toml_edit::Value::InlineTable(toml_edit::InlineTable::new()),
                    Part::Index(_) => toml_edit::Value::Array(toml_edit::Array::new()),
                });
                edit_toml(&mut new, rest, value)?;
                new
            };
            table.insert(key, child);
        }
        Part::Index(index) => {
            ensure!(rest.is_empty(), "expected a complete TOML array entry");
            if let Some(tables) = item.as_array_of_tables_mut() {
                let toml_edit::Value::InlineTable(table) = value else {
                    bail!("expected a TOML array table");
                };
                let mut table = table.into_table();
                if let Some(old) = tables.get_mut(*index) {
                    table.set_position(old.position().unwrap_or_default());
                    *table.decor_mut() = old.decor().clone();
                    *old = table;
                } else {
                    ensure!(*index == tables.len(), "invalid TOML array position");
                    tables.push(table);
                }
            } else {
                let array = item
                    .as_array_mut()
                    .context("settings parent is not an array")?;
                if let Some(old) = array.get_mut(*index) {
                    let mut value = value;
                    *value.decor_mut() = old.decor().clone();
                    *old = value;
                } else {
                    ensure!(*index == array.len(), "invalid TOML array position");
                    array.push(value);
                }
            }
        }
    }
    Ok(())
}

struct Node {
    span: Range<usize>,
    items: Items,
}

enum Items {
    Object(Vec<(String, Node)>),
    Array(Vec<Node>),
    Scalar,
}

impl Node {
    fn node_at(&self, path: &[Part<'_>]) -> Option<&Self> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self);
        };
        let next = match (first, &self.items) {
            (Part::Key(key), Items::Object(items)) => {
                &items.iter().find(|(name, _)| name == key)?.1
            }
            (Part::Index(index), Items::Array(items)) => items.get(*index)?,
            _ => return None,
        };
        next.node_at(rest)
    }

    fn object_order(&self, path: &mut Vec<String>, order: &mut Vec<Vec<String>>) {
        if let Items::Object(items) = &self.items {
            for (key, value) in items {
                path.push(key.clone());
                order.push(path.clone());
                value.object_order(path, order);
                path.pop();
            }
        }
    }

    fn edit(
        &self,
        bytes: &mut Vec<u8>,
        path: &[Part<'_>],
        value: Value,
        depth: usize,
    ) -> Result<Option<JsonInsertion>> {
        let Some((first, rest)) = path.split_first() else {
            let next = replace_json(&bytes[self.span.clone()], value)?;
            bytes.splice(self.span.clone(), next);
            return Ok(None);
        };
        let (last, mut addition) = match (first, &self.items) {
            (Part::Key(key), Items::Object(entries)) => {
                if let Some((_, child)) = entries.iter().find(|(existing, _)| existing == key) {
                    return child.edit(bytes, rest, value, depth + 1);
                }
                (
                    entries.last().map(|(_, node)| node),
                    format!("{}: ", serde_json::to_string(key)?),
                )
            }
            (Part::Index(index), Items::Array(entries)) => {
                if let Some(child) = entries.get(*index) {
                    return child.edit(bytes, rest, value, depth + 1);
                }
                ensure!(*index == entries.len(), "invalid JSON array position");
                (entries.last(), String::new())
            }
            _ => bail!("settings parent has a different shape"),
        };
        let close = self.span.end - 1;
        let indent = "  ".repeat(depth + 1);
        addition.insert_str(0, &format!("\n{indent}"));
        addition.push_str(&serde_json::to_string(&nested(rest, value)?)?);
        addition.push_str(&format!("\n{}", "  ".repeat(depth)));
        let comma = if let Some(last) = last {
            let mut scanner = Scanner {
                bytes,
                at: last.span.end,
            };
            scanner.layout()?;
            (scanner.at == close).then_some(last.span.end)
        } else {
            None
        };
        let len = addition.len();
        bytes.splice(close..close, addition.bytes());
        if let Some(comma) = comma {
            bytes.insert(comma, b',');
        }
        let start = close + usize::from(comma.is_some());
        Ok(Some(JsonInsertion {
            addition: start..start + len,
            comma,
        }))
    }
}

/// One JSON value's text changed to `value`. An object that holds comments is
/// changed member by member, so its comments stay; a comment right before a
/// member that goes away goes with it.
fn replace_json(old: &[u8], value: Value) -> Result<Vec<u8>> {
    let Items::Object(members) = json_tree(old)?.items else {
        return Ok(serde_json::to_vec(&value)?);
    };
    let Value::Object(value) = value else {
        return Ok(serde_json::to_vec(&value)?);
    };
    if !has_json_comment(old) {
        return Ok(serde_json::to_vec(&Value::Object(value))?);
    }
    let mut next = old.to_vec();
    for (name, _) in &members {
        if !value.contains_key(name) {
            let tree = json_tree(&next)?;
            let Items::Object(left) = &tree.items else {
                bail!("expected a settings object");
            };
            let index = left
                .iter()
                .position(|(key, _)| key == name)
                .context("the settings entry is missing")?;
            let mut scanner = Scanner {
                bytes: &next,
                at: left[index].1.span.end,
            };
            scanner.layout()?;
            let followed = scanner.peek() == b',';
            let after = scanner.at + usize::from(followed);
            let Some(before) = index.checked_sub(1) else {
                next.drain(1..after);
                continue;
            };
            scanner.at = left[before].1.span.end;
            scanner.layout()?;
            let comma = scanner.at;
            scanner.at += 1;
            scanner.layout()?;
            // A comment on the previous member's own line stays with it.
            let line = own_line(&next[comma + 1..scanner.at]);
            let end = if followed {
                after
            } else {
                left[index].1.span.end
            };
            // Its line break stays too unless one follows, so a `//` comment
            // never swallows what comes next.
            let rest = next[end..].iter().find(|byte| !b" \t\r".contains(byte));
            let mut kept = comma + 1 + line;
            if line > 0 && next[kept] == b'\n' && rest != Some(&b'\n') {
                kept += 1;
            }
            next.drain(kept..end);
            if !followed {
                next.remove(comma);
            }
        }
    }
    for (name, wanted) in value {
        let tree = json_tree(&next)?;
        let path = [Part::Key(&name)];
        let current = tree
            .node_at(&path)
            .map(|node| parse_jsonc_value(&next[node.span.clone()]))
            .transpose()?;
        if current.as_ref() != Some(&wanted) {
            tree.edit(&mut next, &path, wanted, 0)?;
        }
    }
    Ok(next)
}

/// How much of the spacing and comments after a comma is on the comma's line.
/// All of it when a comment there goes on to the next line.
fn own_line(layout: &[u8]) -> usize {
    let Some(end) = layout.iter().position(|byte| *byte == b'\n') else {
        return 0;
    };
    let line = layout[..end].trim_ascii();
    if line.is_empty() {
        0
    } else if line.starts_with(b"//") || line.ends_with(b"*/") {
        end
    } else {
        layout.len()
    }
}

fn has_json_comment(bytes: &[u8]) -> bool {
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let mut scanner = Scanner { bytes, at };
                match scanner.string() {
                    Ok(text) => at = text.end,
                    Err(_) => return false,
                }
            }
            b'/' => return true,
            _ => at += 1,
        }
    }
    false
}

/// Changes a table to `new` key by key, so the comments on what stays are kept.
/// A sub-table becomes a one-line table: an entry is one unbroken piece of text.
fn replace_table(old: &mut dyn toml_edit::TableLike, new: &toml_edit::InlineTable) -> Result<()> {
    let gone: Vec<_> = old
        .iter()
        .map(|(key, _)| key.to_owned())
        .filter(|key| !new.contains_key(key))
        .collect();
    for key in gone {
        old.remove(&key);
    }
    for (key, value) in new.iter() {
        let Some(item) = old.get_mut(key) else {
            old.insert(key, Item::Value(value.clone()));
            continue;
        };
        let same = |item: &Item| {
            let mut one = toml_edit::Table::new();
            one.insert("entry", item.clone());
            toml::from_str::<toml::Value>(&one.to_string()).ok()
        };
        let wanted = Item::Value(value.clone());
        if item.is_value() && same(item).is_some_and(|current| Some(current) == same(&wanted)) {
            continue;
        }
        match value {
            toml_edit::Value::InlineTable(value) if item.is_inline_table() => {
                let table = item.as_table_like_mut().context("expected a table")?;
                replace_table(table, value)?;
            }
            _ if item.is_value() => edit_toml(item, &[], value.clone())?,
            _ => {
                // Its header's own spacing does not fit a one-line table.
                old.remove(key);
                old.insert(key, wanted);
            }
        }
    }
    Ok(())
}

fn nested(path: &[Part<'_>], value: Value) -> Result<Value> {
    path.iter().rev().try_fold(value, |child, part| match part {
        Part::Key(key) => Ok(Value::Object(Map::from_iter([(key.to_string(), child)]))),
        Part::Index(0) => Ok(Value::Array(vec![child])),
        Part::Index(_) => bail!("invalid JSON array position"),
    })
}

// Input was parsed and checked for duplicate keys before editing. This pass
// keeps source offsets, including the bytes serde does not retain.
struct Scanner<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scanner<'_> {
    fn peek(&self) -> u8 {
        self.bytes.get(self.at).copied().unwrap_or_default()
    }

    fn layout(&mut self) -> Result<()> {
        loop {
            let rest = &self.bytes[self.at..];
            if self.peek().is_ascii_whitespace() {
                self.at += 1;
            } else if rest.starts_with(b"//") {
                self.at += rest
                    .iter()
                    .position(|c| matches!(c, b'\r' | b'\n'))
                    .unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                self.at += rest[2..]
                    .windows(2)
                    .position(|pair| pair == b"*/")
                    .context("unterminated settings comment")?
                    + 4;
            } else {
                return Ok(());
            }
        }
    }

    fn string(&mut self) -> Result<Range<usize>> {
        ensure!(self.peek() == b'"', "expected a settings key");
        let start = self.at;
        self.at += 1;
        while self.at < self.bytes.len() {
            self.at += match self.peek() {
                b'"' => return Ok(start..self.at + 1),
                b'\\' => 2,
                _ => 1,
            };
        }
        bail!("unterminated settings string")
    }

    fn node(&mut self) -> Result<Node> {
        self.layout()?;
        let start = self.at;
        let items = match self.peek() {
            b'{' => Items::Object(self.items(b'}', |scanner| {
                let key = scanner.string()?;
                scanner.at = key.end;
                let key = serde_json::from_slice(&scanner.bytes[key])
                    .map_err(|_| anyhow::anyhow!("invalid settings key"))?;
                scanner.layout()?;
                ensure!(scanner.peek() == b':', "invalid settings object");
                scanner.at += 1;
                Ok((key, scanner.node()?))
            })?),
            b'[' => Items::Array(self.items(b']', Self::node)?),
            b'"' => {
                self.at = self.string()?.end;
                Items::Scalar
            }
            _ => {
                while self.peek() != 0
                    && !self.peek().is_ascii_whitespace()
                    && !matches!(self.peek(), b',' | b'}' | b']' | b'/')
                {
                    self.at += 1;
                }
                ensure!(self.at > start, "invalid settings value");
                Items::Scalar
            }
        };
        Ok(Node {
            span: start..self.at,
            items,
        })
    }

    fn items<T>(
        &mut self,
        close: u8,
        mut read: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.layout()?;
            if self.peek() == close {
                self.at += 1;
                return Ok(items);
            }
            items.push(read(self)?);
            self.layout()?;
            match self.peek() {
                b',' => self.at += 1,
                byte if byte == close => (),
                _ => bail!("invalid settings collection"),
            }
        }
    }
}

type CommandRule = (Range<usize>, Value);

pub(super) fn command_rule_text(value: &Value) -> Result<String> {
    let fields = value
        .as_object()
        .context("invalid command rule")?
        .iter()
        .map(|(name, value)| format!("{name} = {value}"))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!("prefix_rule({fields})"))
}

pub(super) fn command_rules(bytes: &[u8]) -> Result<Vec<CommandRule>> {
    static CALL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r##"(?m)^\s*(prefix_rule\s*\(\s*((?:[^()"#]+|"(?:[^"\\]|\\.)*")*)\))[^\S\r\n]*(?:#[^\r\n]*)?$"##,
    ).expect("prefix_rule syntax")
    });
    static FIELD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\s*(pattern|decision|justification)\s*=\s*")
            .expect("prefix_rule field syntax")
    });
    let text = std::str::from_utf8(bytes).context("command rules are not UTF-8")?;
    let comment_or_empty = |part: &str| {
        part.lines().all(|line| {
            let line = line.trim();
            line.is_empty() || line.starts_with('#')
        })
    };
    let mut rules = Vec::new();
    let mut end = 0;
    for call in CALL.captures_iter(text) {
        let whole = call.get(0).expect("whole rule match");
        ensure!(
            comment_or_empty(&text[end..whole.start()]),
            "unsupported command rule syntax"
        );
        end = whole.end();
        let mut fields = call[2].trim();
        let mut values = Map::new();
        while !fields.is_empty() {
            let field = FIELD
                .captures(fields)
                .context("unsupported command rule field")?;
            let tail = &fields[field.get(0).expect("rule field match").end()..];
            let mut parser = serde_json::Deserializer::from_str(tail).into_iter::<Value>();
            let value = parser
                .next()
                .and_then(Result::ok)
                .context("unsupported command rule value")?;
            ensure!(
                values.insert(field[1].to_owned(), value).is_none(),
                "duplicate command rule field"
            );
            fields = tail[parser.byte_offset()..].trim();
            if !fields.is_empty() {
                fields = fields
                    .strip_prefix(',')
                    .context("unsupported command rule separator")?
                    .trim();
            }
        }
        ensure!(
            values.get("pattern").and_then(Value::as_array).is_some()
                && values.get("decision").and_then(Value::as_str).is_some(),
            "unsupported command rule shape"
        );
        let call = call.get(1).expect("prefix_rule match");
        rules.push((call.start()..call.end(), Value::Object(values)));
    }
    ensure!(
        comment_or_empty(&text[end..]),
        "unsupported command rule syntax"
    );
    Ok(rules)
}
