//! What the library reader shares with the computer: read the library's files,
//! pick each item's newest version, limit to the allowed Spaces, rank by words.
//! No network, no clock, no host. The version format is PR #2120's own code.
#![allow(dead_code, unused, static_mut_refs)]
pub mod error;
pub mod shared_space;
pub mod store;
use serde_json::{json, Value};
use shared_space::version as v;
use std::collections::{HashMap, HashSet};
use store::format::{memory, page::Locator};

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind { Page, Memory, Rule, Skill }
impl Kind {
    fn of(dir: &str) -> Option<Self> {
        Some(match dir { "pages" => Self::Page, "memories" => Self::Memory, "rules" => Self::Rule, "skills" => Self::Skill, _ => return None })
    }
    fn name(self) -> &'static str {
        match self { Self::Page => "page", Self::Memory => "memory", Self::Rule => "rules", Self::Skill => "skill" }
    }
}

/// One version of one item, as far as a reader needs it.
struct Version {
    sha: String, parents: Vec<String>, ts: String, person: bool, gone: bool,
    title: String, space: Option<String>, text: String, sources: Vec<(String, String)>,
}
impl v::Versioned for Version {
    fn sha(&self) -> &str { &self.sha }
    fn parents(&self) -> Vec<&str> { self.parents.iter().map(String::as_str).collect() }
    fn ts(&self) -> &str { &self.ts }
    fn by_person(&self) -> bool { self.person }
}

struct Doc { kind: Kind, id: String, at: Version, lower: String, other_edit: bool }

#[derive(Default)]
pub struct Library {
    buf: Vec<u8>, long: String,
    versions: HashMap<(Kind, String), Vec<Version>>,
    docs: Vec<Doc>, format: Option<i64>, files: u32,
    /// Items with a file that is not whole: left out, since the newest may be the broken one.
    damaged: HashSet<(Kind, String)>,
    ended: bool,
}

fn field(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into()
}

impl Library {
    /// The next piece of an unpacked archive, cut anywhere.
    pub fn feed(&mut self, piece: &[u8]) {
        self.buf.extend_from_slice(piece);
        let buf = std::mem::take(&mut self.buf);
        let mut at = 0;
        while buf.len() - at >= 512 {
            let h = &buf[at..];
            if h[0] == 0 { self.ended = true; at += 512; continue; }
            let size = usize::from_str_radix(field(&h[124..136]).trim(), 8).unwrap_or(0);
            let whole = 512 + size.div_ceil(512) * 512;
            if h.len() < whole { break; }
            let body = &h[512..512 + size];
            match h[156] {
                b'x' => self.long = long_name(body).unwrap_or_default(),
                b'L' => self.long = field(body),
                b'0' | 0 => {
                    let (name, prefix) = (field(&h[..100]), field(&h[345..500]));
                    let path = if !self.long.is_empty() { std::mem::take(&mut self.long) }
                        else if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
                    self.file(&path, body);
                }
                b'g' => {}
                _ => self.long.clear(),
            }
            at += whole;
        }
        self.buf = buf[at..].to_vec();
    }

    fn file(&mut self, path: &str, body: &[u8]) {
        let parts: Vec<&str> = path.split('/').collect();
        if parts.last() == Some(&"space.json") && !parts.contains(&"members") {
            self.format = serde_json::from_slice::<Value>(body).ok().and_then(|s| s["format"].as_i64());
            return;
        }
        let [.., "members", _, dir, id, name] = parts[..] else { return };
        let (Some(kind), Some(_)) = (Kind::of(dir), v::version_sha(name)) else { return };
        self.files += 1;
        let read = match kind { Kind::Page => page(name, body), Kind::Memory => mem(name, body), _ => text(name, body) };
        match read {
            Some(one) => self.versions.entry((kind, id.into())).or_default().push(one),
            None => { self.damaged.insert((kind, id.into())); }
        }
    }

    /// Everything arrived: keep each item's newest version only.
    pub fn done(&mut self) {
        for ((kind, id), mut all) in std::mem::take(&mut self.versions) {
            if self.damaged.contains(&(kind, id.clone())) { continue; }
            let Some((sha, other_edit)) = v::head_of(&all).map(|h| {
                (h.winner.sha.clone(), h.leaves.iter().any(|l| !l.gone && l.text != h.winner.text))
            }) else { continue };
            let at = all.swap_remove(all.iter().position(|one| one.sha == sha).unwrap());
            if at.gone || (kind == Kind::Rule && id == "undone") { continue; }
            let lower = format!("{}\n{}", at.title, at.text).to_lowercase();
            self.docs.push(Doc { kind, id, at, lower, other_edit });
        }
        self.docs.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    }

    /// `spaces` null: the whole library. A list: only items in those Spaces,
    /// and never personal rules or skills. Checked before anything is ranked.
    fn allowed<'a>(&'a self, spaces: &Value) -> Vec<&'a Doc> {
        let Some(list) = spaces.as_array() else {
            return if spaces.is_null() { self.docs.iter().collect() } else { vec![] };
        };
        self.docs.iter().filter(|d| matches!(d.kind, Kind::Page | Kind::Memory)
            && d.at.space.as_deref().is_some_and(|s| list.iter().any(|one| one == s))).collect()
    }

    /// One question from the service: `{do, spaces, …}`.
    pub fn ask(&self, q: &Value) -> Value {
        if !self.ended || !self.buf.is_empty() { return json!({"error": "The library did not arrive whole. Try again."}); }
        if self.format != Some(1) { return json!({"error": "This library was written by a newer Wenlan, or is not one."}); }
        let docs = self.allowed(&q["spaces"]);
        let brief = |d: &Doc| json!({"id": d.id, "kind": d.kind.name(), "title": title(d), "space": d.at.space, "changed": d.at.ts});
        match q["do"].as_str().unwrap_or_default() {
            "count" => json!({"items": docs.len(), "files": self.files, "damaged": self.damaged.len()}),
            "list" => json!({"items": docs.iter().filter(|d| d.kind == Kind::Page).map(|d| brief(d)).collect::<Vec<_>>()}),
            "search" => {
                let words = words(q["query"].as_str().unwrap_or_default());
                let found: Vec<Value> = rank(&docs, &words).into_iter().take(8).map(|d| {
                    let mut hit = brief(d);
                    hit["text"] = snippet(&d.at.text, &words).into();
                    hit["another_edit_waiting"] = d.other_edit.into();
                    hit
                }).collect();
                json!({"results": found})
            }
            "read" => match docs.iter().find(|d| Some(d.id.as_str()) == q["id"].as_str()) {
                // The same answer for "not there" and "not yours to see".
                None => json!({"error": "Nothing with that id."}),
                Some(d) => {
                    let mut out = brief(d);
                    out["text"] = d.at.text.clone().into();
                    out["another_edit_waiting"] = d.other_edit.into();
                    out["sources"] = d.at.sources.iter().map(|(label, id)| {
                        // A source outside the allowed Spaces is not named.
                        let full = id.strip_prefix("wenlan:").and_then(|r| r.rsplit_once('@')).map(|r| r.0);
                        match full {
                            None => json!({"label": label, "at": id}),
                            Some(id) => match docs.iter().find(|s| s.id == id) {
                                Some(s) => json!({"label": label, "id": id, "text": snippet(&s.at.text, &[])}),
                                None => json!({"label": "A source this connection cannot see"}),
                            },
                        }
                    }).collect::<Vec<_>>().into();
                    out
                }
            },
            "rules" => json!({"rules": docs.iter().filter(|d| d.kind == Kind::Rule && !d.id.starts_with("tool-")).map(|d| json!({"part": d.id, "text": d.at.text})).collect::<Vec<_>>()}),
            _ => json!({"error": "Unknown question."}),
        }
    }
}

fn title(d: &Doc) -> String {
    if d.at.title.is_empty() { d.at.text.chars().take(80).collect() } else { d.at.title.clone() }
}

/// `path=` of a pax header, by its own length field.
fn long_name(body: &[u8]) -> Option<String> {
    let mut rest = body;
    while !rest.is_empty() {
        let gap = rest.iter().position(|b| *b == b' ')?;
        let len: usize = std::str::from_utf8(&rest[..gap]).ok()?.parse().ok()?;
        if len <= gap + 1 || len > rest.len() { return None; }
        if let Some(path) = rest[gap + 1..len - 1].strip_prefix(b"path=") { return Some(String::from_utf8_lossy(path).into()); }
        rest = &rest[len..];
    }
    None
}

fn page(name: &str, body: &[u8]) -> Option<Version> {
    let x = v::parse(name, body).ok()?;
    let space = x.space().map(String::from);
    let at = |l: &Locator| match l { Locator::Wenlan { id, version } => format!("wenlan:{id}@{version}"), Locator::Other(t) => t.clone() };
    let sources = x.page.citations.iter().map(|c| (c.label.clone(), at(&c.locator))).collect();
    Some(Version { sha: x.sha, parents: x.meta.parent.into_iter().chain(x.meta.merged).collect(), ts: x.meta.ts,
        person: x.meta.author.kind == v::AuthorKind::Person, gone: x.meta.archived, title: x.page.title, space, text: x.page.body, sources })
}

fn whole(name: &str, body: &[u8]) -> Option<String> {
    let sha = v::version_sha(name)?;
    (v::sha256_hex(body) == sha).then(|| sha.to_string())
}

fn mem(name: &str, body: &[u8]) -> Option<Version> {
    let sha = whole(name, body)?;
    let mut file = memory::parse(std::str::from_utf8(body).ok()?).ok()?;
    let shared = file.other.shift_remove("shared")?;
    let get = |key: &str| shared.get(key).and_then(|x| x.as_str()).map(String::from);
    let merged = shared.get("merged").and_then(|m| m.as_sequence()).into_iter().flatten().filter_map(|m| m.as_str().map(String::from));
    Some(Version { sha, parents: get("parent").into_iter().chain(merged).collect(), ts: get("ts")?,
        person: shared.get("author")?.get("kind")?.as_str() == Some("person"),
        gone: shared.get("deleted").and_then(|d| d.as_bool()) == Some(true),
        title: file.title.unwrap_or_default(), space: file.space, text: file.text, sources: vec![] })
}

/// Rules and skills: JSON with `parents`, `text`, `at`.
fn text(name: &str, body: &[u8]) -> Option<Version> {
    let sha = whole(name, body)?;
    let j: Value = serde_json::from_slice(body).ok()?;
    let text = j["text"].as_str()?.to_string();
    Some(Version { sha, parents: j["parents"].as_array()?.iter().filter_map(|p| p.as_str().map(String::from)).collect(),
        ts: j["at"].as_str()?.into(), person: true, gone: text.is_empty(), title: String::new(), space: None, text, sources: vec![] })
}

fn cjk(c: char) -> bool { matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}') }

/// Words of a question; Chinese, Japanese and Korean as pairs of characters.
fn words(q: &str) -> Vec<String> {
    const SKIP: &[&str] = &["the", "a", "an", "is", "are", "was", "what", "which", "who", "when", "where", "how", "do", "does", "did", "we", "i", "my", "our", "to", "of", "in", "on", "for", "and", "or", "it", "with", "about", "should", "you"];
    let low = q.to_lowercase();
    let mut out: Vec<String> = Vec::new();
    for run in low.split(|c: char| !c.is_alphanumeric()) {
        let chars: Vec<char> = run.chars().collect();
        let mut i = 0;
        while i < chars.len() {
            let start = i;
            let kind = cjk(chars[i]);
            while i < chars.len() && cjk(chars[i]) == kind { i += 1; }
            let part = &chars[start..i];
            if kind && part.len() > 2 { out.extend(part.windows(2).map(|w| w.iter().collect())); } else { out.push(part.iter().collect()); }
        }
    }
    out.retain(|w| !SKIP.contains(&w.as_str()));
    out.sort(); out.dedup(); out.truncate(32);
    out
}

/// How often `word` starts a word of `text` (anywhere for Chinese).
fn hits(text: &str, word: &str) -> usize {
    let any = word.chars().next().is_some_and(cjk);
    text.match_indices(word).filter(|(at, _)| any || !text[..*at].chars().next_back().is_some_and(|c| c.is_alphanumeric() && !cjk(c))).take(20).count()
}

fn rank<'a>(docs: &[&'a Doc], words: &[String]) -> Vec<&'a Doc> {
    let n = docs.len() as f64;
    let avg = docs.iter().map(|d| d.lower.len()).sum::<usize>() as f64 / n.max(1.0);
    let found: Vec<(&Doc, Vec<usize>)> = docs.iter().map(|d| (*d, words.iter().map(|w| hits(&d.lower, w)).collect::<Vec<_>>()))
        .filter(|(_, c)| c.iter().any(|c| *c > 0)).collect();
    let seen: Vec<f64> = (0..words.len()).map(|i| found.iter().filter(|(_, c)| c[i] > 0).count() as f64).collect();
    let mut out: Vec<(f64, &Doc)> = found.iter().map(|(d, counts)| {
        let score = counts.iter().zip(&seen).map(|(c, s)| {
            let c = *c as f64;
            (1.0 + (n - s + 0.5) / (s + 0.5)).ln() * c * 2.2 / (c + 1.2 * (0.25 + 0.75 * d.lower.len() as f64 / avg))
        }).sum();
        (score, *d)
    }).collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    out.into_iter().map(|o| o.1).collect()
}

/// Up to 400 characters around the line that holds most of the words.
fn snippet(text: &str, words: &[String]) -> String {
    let line = text.lines().enumerate().max_by_key(|(i, l)| { let l = l.to_lowercase(); (words.iter().filter(|w| hits(&l, w) > 0).count(), usize::MAX - i) }).map(|(i, _)| i).unwrap_or(0);
    text.lines().skip(line).collect::<Vec<_>>().join("\n").chars().take(400).collect()
}

#[no_mangle] pub unsafe extern "C" fn free(p: *mut u8, n: usize) { drop(Vec::from_raw_parts(p, 0, n)) }
static mut LIBRARY: Option<Library> = None;
static mut ANSWER: Vec<u8> = Vec::new();
#[no_mangle] pub extern "C" fn alloc(n: usize) -> *mut u8 { let mut x = Vec::with_capacity(n); let p = x.as_mut_ptr(); std::mem::forget(x); p }
#[no_mangle] pub unsafe extern "C" fn reset() { LIBRARY = Some(Library::default()) }
#[no_mangle] pub unsafe extern "C" fn feed(p: *const u8, n: usize) { LIBRARY.as_mut().unwrap().feed(std::slice::from_raw_parts(p, n)) }
#[no_mangle] pub unsafe extern "C" fn done() { LIBRARY.as_mut().unwrap().done() }
#[no_mangle] pub unsafe extern "C" fn ask(p: *const u8, n: usize) -> usize {
    let q = serde_json::from_slice(std::slice::from_raw_parts(p, n)).unwrap_or(Value::Null);
    ANSWER = LIBRARY.as_ref().unwrap().ask(&q).to_string().into_bytes(); ANSWER.len()
}
#[no_mangle] pub unsafe extern "C" fn answer() -> *const u8 { ANSWER.as_ptr() }
