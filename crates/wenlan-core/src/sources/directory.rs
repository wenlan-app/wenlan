// SPDX-License-Identifier: Apache-2.0
//! Directory source connector — walk a local filesystem tree and collect
//! indexable files (md, txt, pdf) with size and symlink guards.

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::quality_gate::{is_cjk_char, meaningful_word_count, QualityGate};
use crate::sources::obsidian::note_to_documents;
use crate::sources::RawDocument;
use crate::tuning::GateConfig;

/// Maximum file size for text/markdown files (1 MB).
pub(crate) const MAX_TEXT_SIZE: u64 = 1024 * 1024;

/// Maximum file size for PDF files (10 MB).
const MAX_PDF_SIZE: u64 = 10 * 1024 * 1024;

/// Minimum extracted text required before a parsed file is worth ingesting.
/// Guards against image-only / garbage PDFs (no OCR in v1) and near-empty files.
const MIN_EXTRACTED_WORDS: usize = 5;
const MIN_EXTRACTED_NON_WS_CHARS: usize = 20;

/// Directories to skip during traversal (relative path components).
const SKIP_DIRS: &[&str] = &[
    ".git",
    ".obsidian",
    "node_modules",
    ".cache",
    ".venv",
    "venv",
];

/// One walk of a folder: the files to read, and what kept others from being
/// read. A path in `unreadable` or `too_large` is still there, so what it gave
/// before must never be removed as if it had been deleted.
#[derive(Debug, Default, PartialEq)]
pub struct FolderScan {
    /// Every file to read, sorted.
    pub files: Vec<PathBuf>,
    /// Folders (or entries) the computer would not let us look into.
    pub unreadable: Vec<PathBuf>,
    /// Files of a supported kind over its size limit.
    pub too_large: Vec<PathBuf>,
    /// Files of a kind Wenlan does not read.
    pub unsupported: Vec<PathBuf>,
}

impl FolderScan {
    /// Whether a file missing from `files` may still exist, because it sits
    /// at or below a path that could not be read.
    pub fn may_still_exist(&self, path: &Path) -> bool {
        self.unreadable
            .iter()
            .any(|blocked| path.starts_with(blocked))
    }
}

/// The entries of one folder with their file types. A folder or an entry that
/// cannot be read is added to `unreadable` instead of passing for an empty
/// or missing one.
pub(crate) fn read_folder(
    dir: &Path,
    unreadable: &mut Vec<PathBuf>,
) -> Vec<(PathBuf, fs::FileType)> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            // Removed while the scan ran: really gone.
            if error.kind() != std::io::ErrorKind::NotFound {
                log::warn!("[scan] cannot read folder {}: {error}", dir.display());
                unreadable.push(dir.to_path_buf());
            }
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            unreadable.push(dir.to_path_buf());
            break;
        };
        let path = entry.path();
        // Follows links, as each caller's own link rule expects; a link that
        // leads nowhere comes back as the link it is.
        let metadata = fs::metadata(&path).or_else(|error| match error.kind() {
            std::io::ErrorKind::NotFound => fs::symlink_metadata(&path),
            _ => Err(error),
        });
        match metadata {
            Ok(metadata) => out.push((path, metadata.file_type())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => unreadable.push(path),
        }
    }
    out
}

/// Scan a directory tree and return all indexable files (md, txt, pdf, docx).
///
/// # Behavior
/// - Walks recursively, following directory structure
/// - Does NOT follow symlinks (prevents cycles)
/// - Skips hidden directories and files (leading '.')
/// - Skips known non-indexable directories (`.git`, `.obsidian`, etc.)
/// - Filters to supported extensions only
/// - Applies per-file size caps (1MB for text/md, 10MB for pdf)
/// - Single-file root: if root is a file, yields exactly it (no validation)
///
/// # Returns
/// A vector of `PathBuf` to all indexable files found, sorted.
pub fn scan_directory(root: &Path) -> Vec<PathBuf> {
    scan_folder(root).files
}

/// [`scan_directory`], also saying what it could not read or left out for
/// its size.
pub fn scan_folder(root: &Path) -> FolderScan {
    let mut scan = FolderScan::default();

    // If root is a file, yield it as-is.
    if root.is_file() {
        scan.files.push(root.to_path_buf());
        return scan;
    }

    // If root is not a directory, return empty.
    if !root.is_dir() {
        return scan;
    }

    walk_recursive(root, root, &mut scan);
    scan.files.sort();
    scan.too_large.sort();
    scan.unsupported.sort();
    scan
}

/// Whether `candidate` is a file the directory walker would admit under a
/// directory root. This lets callers queue one known file without scanning the
/// entire tree while keeping hidden-path, symlink, skipped-directory,
/// extension, and size rules aligned with [`scan_directory`]. A registered
/// single-file root follows the walker's existing behavior and is admitted as
/// its sole file.
pub fn is_directory_file_indexable(root: &Path, candidate: &Path) -> bool {
    if root.is_file() {
        return candidate == root;
    }
    directory_path_is_allowed(root, candidate, false)
        && candidate.is_file()
        && is_indexable(candidate)
}

/// Whether the directory sync parser supports a file's extension. Callers may
/// use this to preserve legacy handling for formats that have no canonical
/// Directory representation.
pub fn is_directory_format_supported(candidate: &Path) -> bool {
    matches!(
        candidate
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("md" | "txt" | "pdf" | "docx")
    )
}

/// Whether a file is structurally safe to handle under a Directory root,
/// independently of extension and size limits. This shares hidden-path,
/// symlink, and skipped-directory rules with the recursive scanner.
pub fn is_directory_path_admissible(root: &Path, candidate: &Path) -> bool {
    if root.is_file() {
        return candidate == root && candidate.is_file();
    }
    directory_path_is_allowed(root, candidate, false) && candidate.is_file()
}

/// Shared relative-path, symlink, and skipped-directory policy for both the
/// recursive walker and one-file admission.
fn directory_path_is_allowed(root: &Path, candidate: &Path, is_directory: bool) -> bool {
    if !root.is_dir() || candidate == root || !candidate.starts_with(root) {
        return false;
    }
    let Ok(relative) = candidate.strip_prefix(root) else {
        return false;
    };
    let components: Vec<_> = relative.components().collect();
    if components.is_empty() {
        return false;
    }

    let mut current = root.to_path_buf();
    for (index, component) in components.iter().enumerate() {
        let Component::Normal(name) = component else {
            return false;
        };
        // `~$name.docx` is the lock file Word keeps beside a document that is
        // open: a few bytes, never a document, and rewritten on every open.
        let shown = name.to_string_lossy();
        if shown.starts_with('.')
            || shown.starts_with("~$")
            || ((index + 1 < components.len() || is_directory)
                && name
                    .to_str()
                    .is_some_and(|directory| SKIP_DIRS.contains(&directory)))
        {
            return false;
        }
        current.push(name);
        if fs::symlink_metadata(&current)
            .map(|metadata| metadata.file_type().is_symlink())
            .unwrap_or(true)
        {
            return false;
        }
    }
    true
}

/// Recursively walk a directory, collecting indexable files.
fn walk_recursive(root: &Path, dir: &Path, scan: &mut FolderScan) {
    for (path, file_type) in read_folder(dir, &mut scan.unreadable) {
        // Recurse into a directory (but skip known non-indexable dirs).
        if file_type.is_dir() {
            if directory_path_is_allowed(root, &path, true) {
                walk_recursive(root, &path, scan);
            }
        } else if file_type.is_file() && directory_path_is_allowed(root, &path, false) {
            if is_indexable(&path) {
                scan.files.push(path);
            } else if is_directory_format_supported(&path) {
                scan.too_large.push(path);
            } else {
                scan.unsupported.push(path);
            }
        }
    }
}

/// The largest file of this kind that is read, or `None` for a kind that is
/// not supported.
fn size_limit(path: &Path) -> Option<u64> {
    match file_extension(path)?.as_str() {
        "md" | "txt" => Some(MAX_TEXT_SIZE),
        "pdf" => Some(MAX_PDF_SIZE),
        "docx" => Some(super::docx::MAX_DOCX_SIZE),
        _ => None,
    }
}

/// Why a file someone picked by itself will not be read, and what to do about
/// it. `None` when it is a supported kind within its size limit.
pub fn refusal_for_file(path: &Path) -> Option<String> {
    let Some(limit) = size_limit(path) else {
        return Some(
            "Wenlan cannot read this kind of file. It reads .md, .txt, .pdf and .docx. \
             Save it as one of those and add that file."
                .to_string(),
        );
    };
    let size = fs::metadata(path).ok()?.len();
    (size > limit).then(|| {
        format!(
            "This file is too large to read: {:.1} MB, and the limit for this kind is {} MB. \
             Split it into smaller files and add those.",
            size as f64 / (1024.0 * 1024.0),
            limit / (1024 * 1024)
        )
    })
}

/// Check if a file is indexable: right extension and within size limits.
fn is_indexable(path: &Path) -> bool {
    let Some(limit) = size_limit(path) else {
        return false;
    };
    fs::metadata(path).is_ok_and(|metadata| metadata.len() <= limit)
}

/// Guard against scanning the reserved pages directory.
///
/// Checks if the given path is the pages directory (~/.wenlan/pages),
/// which should never be registered as an ingest source (prevents recursion).
pub fn is_reserved_ingest_root(path: &Path, knowledge_path: &Path) -> bool {
    // Normalize both paths to check for exact match.
    if let (Ok(p1), Ok(p2)) = (path.canonicalize(), knowledge_path.canonicalize()) {
        p1 == p2
    } else {
        // If canonicalization fails, do a simple comparison.
        path == knowledge_path
    }
}

/// Per-file parse result for directory ingest. One bad file maps to a single
/// `Skipped` or `Error` outcome so a folder sync can continue with the rest.
#[derive(Debug)]
pub enum FileOutcome {
    /// File parsed into one or more provenance-stamped documents.
    Ingested(Vec<RawDocument>),
    /// File holds nothing Wenlan can read: an unsupported kind, over its size
    /// limit, or binary data under a text name.
    /// Carries a human reason. Says nothing about the text it holds.
    NotRead(String),
    /// File was read but holds nothing worth ingesting (empty, image-only PDF,
    /// too-short text, quality-gate rejection). Carries a human reason.
    Skipped(String),
    /// File could not be parsed (read failure, malformed PDF). Carries detail.
    Error(String),
}

/// Convert an in-scope file into folder-provenance-stamped `RawDocument`s.
///
/// Dispatch by extension: `.md` goes through the Obsidian note parser
/// (frontmatter + wikilinks, safe on plain markdown); `.txt` is read and
/// decoded (non-UTF-8 via BOM/heuristic detection); `.pdf` and `.docx` are text-extracted.
/// Every produced document is stamped `source="memory"`, `source_agent="folder"`,
/// `source_id="{source_id}::{path}"`, and the file's SHA-256 `content_hash`.
///
/// This is a **synchronous, CPU-bound** helper. PDF extraction in particular can
/// be heavy; callers on an async request path MUST run it inside
/// `spawn_blocking` — never inline on an HTTP handler.
///
/// One bad file never aborts: a read/parse failure returns `Error`, an
/// out-of-scope or empty file returns `Skipped`, and a panicking PDF parser is
/// caught and mapped to `Error`. This function does not panic on bad input.
pub fn file_to_documents(
    source_id: &str,
    path: &Path,
    knowledge_path: Option<&Path>,
) -> FileOutcome {
    let ext = match file_extension(path) {
        Some(ext) => ext,
        None => return FileOutcome::NotRead("unsupported file (no extension)".to_string()),
    };

    let Some(size_limit) = size_limit(path) else {
        return FileOutcome::NotRead(format!("unsupported file extension: .{ext}"));
    };

    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(err) => return FileOutcome::Error(format!("metadata read failed: {err}")),
    };
    if !metadata.is_file() {
        return FileOutcome::NotRead("path is not a regular file".to_string());
    }
    if metadata.len() > size_limit {
        return FileOutcome::NotRead(format!(
            "oversized .{ext} file: {} bytes exceeds {size_limit} bytes",
            metadata.len()
        ));
    }

    let bytes = match read_file_bytes(path) {
        Ok(bytes) => bytes,
        Err(err) => return FileOutcome::Error(format!("read failed: {err}")),
    };

    let content_hash = sha256_hex(&bytes);
    let mtime = modified_unix_seconds(&metadata);
    let provenance = provenance_path(path, knowledge_path);

    let docs = match ext.as_str() {
        "md" => {
            let content = decode_text_bytes(&bytes);
            if let Some(detail) = binary_content_detail(&content) {
                return FileOutcome::NotRead(detail);
            }
            // note_to_documents handles frontmatter + wikilinks additively; on
            // plain (non-vault) markdown it just yields the body as one doc.
            note_to_documents(source_id, Path::new(&provenance), &content, mtime)
        }
        "txt" => {
            let content = decode_text_bytes(&bytes);
            if let Some(detail) = binary_content_detail(&content) {
                return FileOutcome::NotRead(detail);
            }
            vec![raw_file_document(
                source_id,
                &provenance,
                path,
                &ext,
                content,
                mtime,
            )]
        }
        "pdf" => match extract_pdf_text(&bytes) {
            Ok(content) => vec![raw_file_document(
                source_id,
                &provenance,
                path,
                &ext,
                content,
                mtime,
            )],
            Err(detail) => return FileOutcome::Error(detail),
        },
        "docx" => match super::docx::extract_docx_text(&bytes) {
            Ok(content) => {
                let mut doc = raw_file_document(source_id, &provenance, path, &ext, content, mtime);
                doc.metadata.insert(
                    "filename".into(),
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                );
                vec![doc]
            }
            Err(super::docx::DocxError::Empty) => {
                return FileOutcome::Skipped(super::docx::DocxError::Empty.to_string())
            }
            Err(error) => return FileOutcome::Error(error.to_string()),
        },
        _ => unreachable!("extension filtered by size_limit match above"),
    };

    finalize_file_documents(docs, &content_hash, &ext)
}

/// Read source bytes for hashing and parsing. DOCX reads stay bounded even if
/// a file grows between a directory scan and enrichment or its sync receipt.
pub fn read_file_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    if file_extension(path).as_deref() == Some("docx") {
        super::docx::read_docx_bytes(path).map_err(std::io::Error::other)
    } else {
        fs::read(path)
    }
}

/// Stamp folder provenance onto every doc, then admit each through the
/// min-text heuristic + quality gate. Returns `Ingested` if any doc survives,
/// otherwise `Skipped` with the collected rejection reasons.
pub(crate) fn finalize_file_documents(
    docs: Vec<RawDocument>,
    content_hash: &str,
    extension: &str,
) -> FileOutcome {
    if docs.is_empty() {
        return FileOutcome::Skipped(format!(".{extension} produced no ingestable content"));
    }

    let gate = QualityGate::new(GateConfig::default());
    let mut admitted = Vec::new();
    let mut rejected = Vec::new();

    for mut doc in docs {
        doc.source = "memory".to_string();
        doc.source_agent = Some("folder".to_string());
        doc.content_hash = Some(content_hash.to_string());
        doc.metadata
            .entry("extension".to_string())
            .or_insert_with(|| extension.to_string());

        // Min-text heuristic first: catches image-only / garbage PDFs before the
        // quality gate so the skip reason is specific (no OCR in v1).
        if let Some(detail) = min_text_rejection_detail(&doc.content) {
            rejected.push(detail);
            continue;
        }

        let result = gate.check_content(&doc.content);
        if result.admitted {
            admitted.push(doc);
        } else {
            let detail = result
                .reason
                .map(|reason| reason.detail())
                .unwrap_or_else(|| "rejected by quality gate".to_string());
            rejected.push(detail);
        }
    }

    if admitted.is_empty() {
        let detail = if rejected.is_empty() {
            "no documents admitted".to_string()
        } else {
            rejected.join("; ")
        };
        FileOutcome::Skipped(detail)
    } else {
        FileOutcome::Ingested(admitted)
    }
}

/// Build a single `RawDocument` from a plain text/pdf file's extracted content.
/// Folder provenance (source/source_agent/content_hash) is stamped later in
/// `finalize_file_documents`, shared with the markdown path.
fn raw_file_document(
    source_id: &str,
    provenance: &str,
    path: &Path,
    extension: &str,
    content: String,
    mtime: i64,
) -> RawDocument {
    let mut metadata = HashMap::new();
    metadata.insert("extension".to_string(), extension.to_string());
    metadata.insert("path".to_string(), provenance.to_string());

    RawDocument {
        source: "memory".to_string(),
        source_id: format!("{source_id}::{provenance}"),
        title: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("untitled")
            .to_string(),
        content,
        last_modified: mtime,
        metadata,
        source_agent: Some("folder".to_string()),
        ..Default::default()
    }
}

/// Lowercased file extension, or `None` when the path has no extension.
fn file_extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// Provenance path: relative to `knowledge_path` when the file lives under it,
/// otherwise the full path. Used in `source_id` and metadata.
///
/// `pub(crate)` so `document_enrichment` can recompute the canonical document
/// `source_id` (`{source_id}::{provenance}`) WITHOUT re-parsing the file on a
/// resumed run — the same mapping `file_to_documents` stamps at parse time.
pub(crate) fn provenance_path(path: &Path, knowledge_path: Option<&Path>) -> String {
    if let Some(root) = knowledge_path {
        if let Ok(relative) = path.strip_prefix(root) {
            return relative.to_string_lossy().to_string();
        }
    }
    path.to_string_lossy().to_string()
}

/// The canonical document `source_id` under which a file's chunks live in
/// `memories`: `{source_id}::{provenance}`.
///
/// This is the ONE authority for that key derivation. The enrichment worker
/// (write side, `document_enrichment::run_document_enrichment`) and folder-sync
/// deletion propagation (delete side, the daemon's `handle_sync_source`) both
/// call it, so the write-vs-delete key can never drift out of sync -- deletion
/// must target exactly the id the write side stamped.
pub fn document_source_id(
    source_id: &str,
    file_path: &Path,
    knowledge_path: Option<&Path>,
) -> String {
    format!(
        "{}::{}",
        source_id,
        provenance_path(file_path, knowledge_path)
    )
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

pub(crate) fn modified_unix_seconds(metadata: &fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|mtime| mtime.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

/// Extract text from PDF bytes, isolating any parser panic as an `Error`.
///
/// `pdf_extract` (via `lopdf`) can panic on malformed/truncated input; wrapping
/// in `catch_unwind` upholds the "one bad file never aborts" contract. This is
/// a sync CPU function — callers on async paths wrap it in `spawn_blocking`.
///
/// That guard covers panics, and only panics: a stack overflow aborts the
/// process instead of unwinding. `lopdf` 0.42 (pulled in by `pdf-extract`
/// 0.12.1) bounds the nesting depth that RUSTSEC-2026-0187 exploited, but any
/// future overflow in the parser would still bypass this guard.
///
/// Before extraction the document goes through [`plan_form_font_scoping`]:
/// `pdf-extract` 0.12 caches fonts by local resource name (`/F1`) for a whole
/// page, Form XObjects drawn on it included, so a form whose own resources
/// rebind `/F1` would otherwise decode with the page's font and return wrong
/// text as `Ok` (issue #617, `tests/pdf_per_page_font_decoding.rs`). That step
/// is best-effort: if it fails, or the rewritten document fails to extract,
/// the untouched document is extracted exactly as `pdf-extract` would.
pub fn extract_pdf_text(bytes: &[u8]) -> Result<String, String> {
    let parsed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        extract_pdf_text_scoped(bytes)
    }));
    match parsed {
        Ok(Ok(text)) => Ok(normalize_extracted_text(&text)),
        Ok(Err(err)) => Err(format!("pdf parse failed: {err}")),
        Err(_) => Err("pdf parse failed: parser panicked on malformed input".to_string()),
    }
}

/// Extract exactly one physical PDF page without treating an intermediate error as EOF.
/// The same font resource isolation as whole-document extraction is applied.
pub fn extract_pdf_page(bytes: &[u8], page: u32) -> Result<(String, u32), String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut doc = load_pdf_for_extraction(bytes).map_err(|e| e.to_string())?;
        let count = u32::try_from(doc.get_pages().len()).map_err(|_| "too many PDF pages")?;
        if page == 0 || page > count {
            return Err("PDF page is out of range".to_owned());
        }
        let rewritten = plan_form_font_scoping(&doc);
        apply_form_font_scoping(&mut doc, rewritten);
        let mut text = String::new();
        let mut output = pdf_extract::PlainTextOutput::new(&mut text);
        pdf_extract::output_doc_page(&doc, &mut output, page).map_err(|e| e.to_string())?;
        Ok((normalize_extracted_text(&text), count))
    }))
    .unwrap_or_else(|_| Err("PDF page extraction panicked".to_owned()))
}

/// `pdf_extract::extract_text_from_mem`, with form font names scoped first.
fn extract_pdf_text_scoped(bytes: &[u8]) -> Result<String, pdf_extract::OutputError> {
    let mut doc = load_pdf_for_extraction(bytes)?;
    let rewritten = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        plan_form_font_scoping(&doc)
    }))
    .unwrap_or_default();
    if rewritten.is_empty() {
        return output_pdf_text(&doc);
    }
    apply_form_font_scoping(&mut doc, rewritten);
    let scoped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| output_pdf_text(&doc)));
    match scoped {
        Ok(Ok(text)) => Ok(text),
        // Never let the rewrite turn a document that extracted before into a
        // failure: retry on a fresh, untransformed copy.
        _ => output_pdf_text(&load_pdf_for_extraction(bytes)?),
    }
}

/// Load and, like `pdf-extract`'s private `maybe_decrypt`, open an encrypted
/// document with the empty user password (an error otherwise).
fn load_pdf_for_extraction(bytes: &[u8]) -> Result<lopdf::Document, pdf_extract::OutputError> {
    let mut doc = lopdf::Document::load_mem(bytes)?;
    if doc.is_encrypted() {
        doc.decrypt("")?;
    }
    Ok(doc)
}

fn output_pdf_text(doc: &lopdf::Document) -> Result<String, pdf_extract::OutputError> {
    let mut text = String::new();
    {
        let mut output = pdf_extract::PlainTextOutput::new(&mut text);
        pdf_extract::output_doc(doc, &mut output)?;
    }
    Ok(text)
}

/// Upper bound on Form XObject visits while mapping which pages draw which
/// forms. Past it the walk stops; forms already found are still rewritten, but
/// without the "shares the page's font dictionary" shortcut (renaming is always
/// safe, only slower), and forms not yet reached keep their names.
const MAX_FORM_VISITS: usize = 100_000;
/// Upper bound on `/Parent` hops when resolving a page's inherited resources.
const MAX_PAGE_TREE_DEPTH: usize = 64;

/// Identity of a `/Font` resource dictionary: either its own indirect object,
/// or the indirect object (resources dictionary, page, or form) it sits in
/// directly. Two resource scopes share font names only when this is equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum FontDictId {
    Indirect(lopdf::ObjectId),
    DirectIn(lopdf::ObjectId),
}

/// Which page-level font dictionaries a form is drawn under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageFonts {
    Uniform(Option<FontDictId>),
    Mixed,
}

impl PageFonts {
    fn observe(&mut self, page_fonts: Option<FontDictId>) {
        if let PageFonts::Uniform(seen) = *self {
            if seen != page_fonts {
                *self = PageFonts::Mixed;
            }
        }
    }
}

/// One form's rewrite: its new private `/Resources` and decoded content.
#[derive(Debug)]
struct FormFontRewrite {
    form_id: lopdf::ObjectId,
    resources: lopdf::Dictionary,
    content: Vec<u8>,
}

/// Plan the rewrite that gives every Form XObject with its own
/// `/Resources /Font` dictionary font resource names no other scope in the
/// document uses, and its `Tf` operands to match. Read-only: any lopdf error
/// skips the affected page or form, so the plan holds only complete rewrites,
/// which [`apply_form_font_scoping`] installs.
///
/// `pdf-extract` 0.12.1 keys its font cache by local name for a whole page,
/// recursing into forms through the same cache, so a page's `/F1` and a
/// form's `/F1` decode with whichever was set first. Renaming the form's fonts
/// to `/F1_wl<form obj>_<gen>` makes the cache key unique per scope without
/// patching `pdf-extract` (a fork was ruled out in #617).
///
/// Shape of the rewrite, chosen so it can only remove a collision:
/// - Each rewritten form gets a new *direct* `/Resources` dictionary (a copy
///   with the renamed `/Font`), so shared resource and font objects are never
///   mutated. The original keys stay alongside the aliases, so a nested form
///   that inherits these resources still resolves its own `Tf` names.
/// - A form is left untouched when every page that draws it uses the very
///   same font dictionary object (names then mean the same fonts), when its
///   content does not decode, or when it never selects one of its own fonts.
/// - Shared forms are rewritten once, whichever pages draw them.
///
/// Not covered: Type3 glyph procedures, annotation appearance streams, and
/// patterns (none of which `pdf-extract` reads text from), and a form without
/// its own `/Resources`, which inherits its parent's names as before.
fn plan_form_font_scoping(doc: &lopdf::Document) -> Vec<FormFontRewrite> {
    use std::collections::{BTreeMap, HashSet};

    // Every font resource name in use, so aliases cannot collide with one.
    let mut used_names: HashSet<Vec<u8>> = HashSet::new();
    // form id -> (own resources, own font dict identity, own font dict).
    #[allow(clippy::type_complexity)]
    let mut forms: BTreeMap<
        lopdf::ObjectId,
        (&lopdf::Dictionary, FontDictId, &lopdf::Dictionary),
    > = BTreeMap::new();
    let mut reached: HashMap<lopdf::ObjectId, PageFonts> = HashMap::new();
    let mut visits = 0usize;
    let mut exhaustive = true;

    for page_id in doc.get_pages().into_values() {
        let Some((page_host, page_resources)) = inherited_page_resources(doc, page_id) else {
            continue;
        };
        let page_fonts = font_dict_of(doc, page_host, page_resources);
        if let Some((_, fonts)) = page_fonts {
            used_names.extend(fonts.iter().map(|(name, _)| name.clone()));
        }
        let page_fonts = page_fonts.map(|(id, _)| id);

        let mut seen_on_page: HashSet<lopdf::ObjectId> = HashSet::new();
        let mut pending = vec![page_resources];
        while let Some(resources) = pending.pop() {
            let Some(xobjects) = resources
                .get(b"XObject")
                .ok()
                .and_then(|obj| doc.dereference(obj).ok())
                .and_then(|(_, obj)| obj.as_dict().ok())
            else {
                continue;
            };
            for (_, entry) in xobjects.iter() {
                let Ok((Some(form_id), lopdf::Object::Stream(form))) = doc.dereference(entry)
                else {
                    continue;
                };
                if form
                    .dict
                    .get(b"Subtype")
                    .and_then(lopdf::Object::as_name)
                    .ok()
                    != Some(b"Form".as_slice())
                {
                    continue;
                }
                if !seen_on_page.insert(form_id) {
                    continue;
                }
                visits += 1;
                if visits > MAX_FORM_VISITS {
                    exhaustive = false;
                    break;
                }
                reached
                    .entry(form_id)
                    .or_insert(PageFonts::Uniform(page_fonts))
                    .observe(page_fonts);
                let Some((form_host, form_resources)) = form
                    .dict
                    .get(b"Resources")
                    .ok()
                    .and_then(|obj| doc.dereference(obj).ok())
                    .and_then(|(id, obj)| obj.as_dict().ok().map(|d| (id.unwrap_or(form_id), d)))
                else {
                    // Inherits the parent's resources, whose XObjects are
                    // already being walked.
                    continue;
                };
                if let Some((font_id, fonts)) = font_dict_of(doc, form_host, form_resources) {
                    used_names.extend(fonts.iter().map(|(name, _)| name.clone()));
                    forms
                        .entry(form_id)
                        .or_insert((form_resources, font_id, fonts));
                }
                pending.push(form_resources);
            }
            if !exhaustive {
                break;
            }
        }
        if !exhaustive {
            break;
        }
    }

    let mut rewrites = Vec::new();
    for (form_id, (resources, font_id, fonts)) in forms {
        let shares_page_fonts = reached.get(&form_id) == Some(&PageFonts::Uniform(Some(font_id)));
        if exhaustive && shares_page_fonts {
            continue;
        }
        if let Some(rewrite) = rewrite_form_fonts(doc, form_id, resources, fonts, &mut used_names) {
            rewrites.push(rewrite);
        }
    }
    rewrites
}

/// Install a plan from [`plan_form_font_scoping`]. Each rewrite is
/// self-contained, so applying any subset leaves a consistent document.
fn apply_form_font_scoping(doc: &mut lopdf::Document, rewrites: Vec<FormFontRewrite>) {
    for rewrite in rewrites {
        if let Ok(lopdf::Object::Stream(stream)) = doc.get_object_mut(rewrite.form_id) {
            stream
                .dict
                .set("Resources", lopdf::Object::Dictionary(rewrite.resources));
            stream.set_plain_content(rewrite.content);
        }
    }
}

/// A page's `/Resources`, inherited through `/Parent` the way `pdf-extract`
/// resolves it, with the indirect object that directly holds them.
fn inherited_page_resources(
    doc: &lopdf::Document,
    page_id: lopdf::ObjectId,
) -> Option<(lopdf::ObjectId, &lopdf::Dictionary)> {
    let mut node_id = page_id;
    for _ in 0..MAX_PAGE_TREE_DEPTH {
        let node = doc.get_dictionary(node_id).ok()?;
        if let Ok(obj) = node.get(b"Resources") {
            let (res_id, res) = doc.dereference(obj).ok()?;
            return res.as_dict().ok().map(|d| (res_id.unwrap_or(node_id), d));
        }
        node_id = node
            .get(b"Parent")
            .and_then(lopdf::Object::as_reference)
            .ok()?;
    }
    None
}

/// The `/Font` dictionary of a resources dictionary held by `host`, with its
/// identity.
fn font_dict_of<'a>(
    doc: &'a lopdf::Document,
    host: lopdf::ObjectId,
    resources: &'a lopdf::Dictionary,
) -> Option<(FontDictId, &'a lopdf::Dictionary)> {
    let (font_ref, fonts) = doc.dereference(resources.get(b"Font").ok()?).ok()?;
    let fonts = fonts.as_dict().ok()?;
    let id = match font_ref {
        Some(id) => FontDictId::Indirect(id),
        None => FontDictId::DirectIn(host),
    };
    Some((id, fonts))
}

/// Build one form's rewrite, or `None` when it cannot or need not change.
fn rewrite_form_fonts(
    doc: &lopdf::Document,
    form_id: lopdf::ObjectId,
    resources: &lopdf::Dictionary,
    fonts: &lopdf::Dictionary,
    used_names: &mut std::collections::HashSet<Vec<u8>>,
) -> Option<FormFontRewrite> {
    use lopdf::content::Content;
    use lopdf::Object;

    let Object::Stream(form) = doc.get_object(form_id).ok()? else {
        return None;
    };

    let mut aliases: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    let mut scoped_fonts = fonts.clone();
    for (name, font) in fonts.iter() {
        let mut alias = name.clone();
        alias.extend_from_slice(format!("_wl{}_{}", form_id.0, form_id.1).as_bytes());
        while used_names.contains(&alias) {
            alias.push(b'_');
        }
        used_names.insert(alias.clone());
        scoped_fonts.set(alias.clone(), font.clone());
        aliases.insert(name.clone(), alias);
    }

    // Same bytes `pdf-extract` would decode (its private `get_contents`).
    let plain = if form.filters().is_ok() {
        form.decompressed_content()
            .unwrap_or_else(|_| form.content.clone())
    } else {
        form.content.clone()
    };
    let mut content = Content::decode(&plain).ok()?;
    let mut renamed = 0usize;
    for operation in &mut content.operations {
        if operation.operator != "Tf" {
            continue;
        }
        if let Some(Object::Name(name)) = operation.operands.first_mut() {
            if let Some(alias) = aliases.get(name.as_slice()) {
                *name = alias.clone();
                renamed += 1;
            }
        }
    }
    if renamed == 0 {
        return None;
    }
    let content = content.encode().ok()?;

    let mut scoped_resources = resources.clone();
    scoped_resources.set("Font", Object::Dictionary(scoped_fonts));
    Some(FormFontRewrite {
        form_id,
        resources: scoped_resources,
        content,
    })
}

/// Decode raw file bytes to a `String`, tolerating non-UTF-8 encodings.
/// BOM detection first (UTF-8/16), then a UTF-16 heuristic (null-byte density;
/// before UTF-8, because ASCII in UTF-16 is also valid UTF-8 full of NULs),
/// then valid UTF-8, then an East Asian encoding (Big5, GBK, Shift-JIS and so
/// on), finally Windows-1252, which is lossless for single-byte inputs.
pub(crate) fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (text, _, _) = encoding.decode(&bytes[bom_len..]);
        return text.into_owned();
    }

    if looks_like_utf16_le(bytes) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(bytes);
        return text.into_owned();
    }
    if looks_like_utf16_be(bytes) {
        let (text, _, _) = encoding_rs::UTF_16BE.decode(bytes);
        return text.into_owned();
    }

    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_string();
    }

    decode_east_asian(bytes)
        .unwrap_or_else(|| encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned())
}

/// The text when `bytes` look like an East Asian encoding. The detector takes
/// a lone Western symbol for one too ("25 \u{B5}m" as Big5) and a line
/// of dashes, so two different such characters must stand side by side.
fn decode_east_asian(bytes: &[u8]) -> Option<String> {
    let mut detector = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Deny);
    detector.feed(bytes, true);
    let encoding = detector.guess(None, chardetng::Utf8Detection::Deny);
    if encoding.is_single_byte() {
        return None;
    }
    let (text, _) = encoding.decode_without_bom_handling(bytes);
    let side_by_side = text
        .chars()
        .zip(text.chars().skip(1))
        .any(|(a, b)| a != b && is_cjk_char(a) && is_cjk_char(b));
    side_by_side.then(|| text.into_owned())
}

/// Why decoded content is not text a person wrote, or `None` when it is.
/// Binary data under a text name decodes to control and replacement
/// characters; real text has almost none. Escape, backspace and
/// the field separators count as text: logs carry them.
pub(crate) fn binary_content_detail(content: &str) -> Option<String> {
    let mut total = 0usize;
    let mut unreadable = 0usize;
    for c in content.chars() {
        total += 1;
        let layout = matches!(
            c,
            '\u{01}' | '\t' | '\n' | '\r' | '\u{08}' | '\u{0C}' | '\u{1B}'..='\u{1F}'
        );
        if c == '\u{FFFD}' || (c.is_control() && !layout) {
            unreadable += 1;
        }
    }
    (unreadable * 50 > total).then(|| {
        "not readable as text: the file holds binary data or an unknown encoding; \
         if it is a text file, save it as UTF-8 and add it again"
            .to_string()
    })
}

fn looks_like_utf16_le(bytes: &[u8]) -> bool {
    looks_like_utf16(bytes, 1)
}

fn looks_like_utf16_be(bytes: &[u8]) -> bool {
    looks_like_utf16(bytes, 0)
}

/// Heuristic: BOM-less UTF-16 text has a null byte in most code-unit halves
/// (the high byte of Latin/ASCII characters). `zero_offset` selects the half
/// (0 = big-endian high byte first, 1 = little-endian); the other half must hold
/// the letters, so a log that starts with a run of NULs is not taken for UTF-16.
fn looks_like_utf16(bytes: &[u8], zero_offset: usize) -> bool {
    let sample_len = bytes.len().min(64);
    if sample_len < 4 {
        return false;
    }
    let pairs = sample_len / 2;
    let zero_count = (0..pairs)
        .filter(|i| bytes[i * 2 + zero_offset] == 0 && bytes[i * 2 + 1 - zero_offset] != 0)
        .count();
    zero_count * 2 >= pairs
}

/// Collapse extracted PDF whitespace runs into single spaces so downstream
/// word/char heuristics and chunking see clean text.
fn normalize_extracted_text(content: &str) -> String {
    content.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reject content with too little real text (image-only/garbage PDFs, near-empty
/// files). Returns a human reason when below floor, `None` when it passes.
fn min_text_rejection_detail(content: &str) -> Option<String> {
    // Shared with the quality gate's own floor so a CJK file isn't skipped
    // here by a plain split_whitespace count and then admitted (or vice
    // versa) by quality_gate.rs's CJK-aware one.
    let words = meaningful_word_count(content);
    // Weight each CJK char as 2 toward the floor, the same way the quality
    // gate treats CJK content as denser than a plain char count suggests:
    // CJK scripts have no whitespace between words, so an all-CJK file with
    // real content can still be short in raw char count.
    let non_ws_chars: usize = content
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if is_cjk_char(c) { 2 } else { 1 })
        .sum();

    if words == 0 || non_ws_chars == 0 {
        return Some("no extractable text (no OCR in v1)".to_string());
    }
    if words < MIN_EXTRACTED_WORDS || non_ws_chars < MIN_EXTRACTED_NON_WS_CHARS {
        return Some(format!(
            "extracted text too short: {words} words, {non_ws_chars} non-whitespace chars"
        ));
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use tempfile::TempDir;

    const MAX_TEXT_SIZE: u64 = 1024 * 1024;
    const MAX_PDF_SIZE: u64 = 10 * 1024 * 1024;

    #[test]
    fn test_scan_empty_directory() {
        let tmp = TempDir::new().unwrap();
        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn test_scan_single_file() {
        let tmp = TempDir::new().unwrap();
        let file_path = tmp.path().join("test.md");
        fs::File::create(&file_path)
            .unwrap()
            .write_all(b"# Test")
            .unwrap();

        let results = scan_directory(&file_path);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0], file_path);
    }

    #[test]
    fn test_scan_filters_extensions() {
        let tmp = TempDir::new().unwrap();

        create_file(tmp.path(), "test.md", b"# Markdown");
        create_file(tmp.path(), "test.txt", b"Text content");
        create_file(tmp.path(), "test.pdf", b"PDF");
        create_file(tmp.path(), "test.DOCX", b"DOCX");
        create_file(tmp.path(), "test.png", b"PNG");
        create_file(tmp.path(), "test.doc", b"DOC");

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 4);

        let names: Vec<_> = results
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()))
            .collect();
        assert!(names.contains(&"test.md"));
        assert!(names.contains(&"test.txt"));
        assert!(names.contains(&"test.pdf"));
        assert!(names.contains(&"test.DOCX"));
        assert!(!names.contains(&"test.png"));
        assert!(!names.contains(&"test.doc"));
    }

    #[test]
    fn docx_failure_is_per_file_and_image_only_is_skipped() {
        let tmp = TempDir::new().unwrap();
        let bad = tmp.path().join("corrupt.docx");
        create_file(tmp.path(), "corrupt.docx", b"not a zip");
        assert!(
            matches!(file_to_documents("folder", &bad, None), FileOutcome::Error(reason) if reason.contains("ZIP"))
        );
        let empty = tmp.path().join("image-only.docx");
        let mut zip = zip::ZipWriter::new(fs::File::create(&empty).unwrap());
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:drawing/></w:r></w:p></w:body></w:document>"#).unwrap();
        zip.finish().unwrap();
        assert!(
            matches!(file_to_documents("folder", &empty, None), FileOutcome::Skipped(reason) if reason.contains("OCR"))
        );
        create_file(
            tmp.path(),
            "good.txt",
            b"This sibling remains ingestible after a corrupt DOCX file fails to parse.",
        );
        assert!(matches!(
            file_to_documents("folder", &tmp.path().join("good.txt"), None),
            FileOutcome::Ingested(_)
        ));
    }

    #[test]
    fn docx_hash_reads_reject_an_oversized_file() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("grown.DOCX");
        fs::File::create(&path)
            .unwrap()
            .set_len(super::super::docx::MAX_DOCX_SIZE + 1)
            .unwrap();
        assert!(read_file_bytes(&path)
            .unwrap_err()
            .to_string()
            .contains("10 MiB"));
        assert!(
            matches!(file_to_documents("folder", &path, None), FileOutcome::NotRead(reason) if reason.contains("oversized"))
        );
    }

    #[test]
    fn test_scan_skips_hidden_files() {
        let tmp = TempDir::new().unwrap();

        create_file(tmp.path(), "visible.md", b"# Visible");
        create_file(tmp.path(), ".hidden.md", b"# Hidden");

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 1);
        assert!(results[0].file_name().unwrap().to_str().unwrap() == "visible.md");
    }

    #[test]
    fn test_scan_skips_word_lock_files() {
        let tmp = TempDir::new().unwrap();
        create_file(tmp.path(), "report.docx", b"not really a docx");
        create_file(tmp.path(), "~$report.docx", b"owner");
        let results = scan_directory(tmp.path());
        assert!(
            results.iter().all(|p| !p.to_string_lossy().contains("~$")),
            "{results:?}"
        );
    }

    #[test]
    fn test_scan_skips_hidden_directories() {
        let tmp = TempDir::new().unwrap();

        fs::create_dir(tmp.path().join("visible")).unwrap();
        fs::create_dir(tmp.path().join(".hidden")).unwrap();

        create_file(&tmp.path().join("visible"), "file.md", b"# Visible");
        create_file(&tmp.path().join(".hidden"), "file.md", b"# Hidden");

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 1);
        assert!(results[0].components().any(|c| c.as_os_str() == "visible"));
    }

    #[test]
    fn test_scan_skips_known_dirs() {
        let tmp = TempDir::new().unwrap();

        fs::create_dir(tmp.path().join(".git")).unwrap();
        fs::create_dir(tmp.path().join(".obsidian")).unwrap();
        fs::create_dir(tmp.path().join("node_modules")).unwrap();

        create_file(&tmp.path().join(".git"), "file.md", b"# Git");
        create_file(&tmp.path().join(".obsidian"), "file.md", b"# Obsidian");
        create_file(
            &tmp.path().join("node_modules"),
            "file.md",
            b"# NodeModules",
        );

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 0);
    }

    #[test]
    fn test_scan_respects_text_size_limit() {
        let tmp = TempDir::new().unwrap();

        let ok_content = vec![b'a'; (MAX_TEXT_SIZE - 1) as usize];
        let mut ok_file = fs::File::create(tmp.path().join("ok.txt")).unwrap();
        ok_file.write_all(&ok_content).unwrap();

        let oversized_content = vec![b'b'; (MAX_TEXT_SIZE + 1) as usize];
        let mut oversized_file = fs::File::create(tmp.path().join("oversized.txt")).unwrap();
        oversized_file.write_all(&oversized_content).unwrap();

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 1);
        assert!(results[0].file_name().unwrap().to_str().unwrap() == "ok.txt");
    }

    #[test]
    fn test_scan_respects_pdf_size_limit() {
        let tmp = TempDir::new().unwrap();

        let ok_content = vec![b'a'; (MAX_PDF_SIZE - 1) as usize];
        let mut ok_file = fs::File::create(tmp.path().join("ok.pdf")).unwrap();
        ok_file.write_all(&ok_content).unwrap();

        let oversized_content = vec![b'b'; (MAX_PDF_SIZE + 1) as usize];
        let mut oversized_file = fs::File::create(tmp.path().join("oversized.pdf")).unwrap();
        oversized_file.write_all(&oversized_content).unwrap();

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 1);
        assert!(results[0].file_name().unwrap().to_str().unwrap() == "ok.pdf");
    }

    #[test]
    fn test_scan_recursive() {
        let tmp = TempDir::new().unwrap();

        fs::create_dir(tmp.path().join("subdir")).unwrap();
        fs::create_dir(tmp.path().join("subdir/nested")).unwrap();

        create_file(tmp.path(), "root.md", b"# Root");
        create_file(&tmp.path().join("subdir"), "sub.md", b"# Sub");
        create_file(&tmp.path().join("subdir/nested"), "nested.md", b"# Nested");

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 3);
    }

    #[test]
    fn test_scan_ignores_symlink_cycles() {
        let tmp = TempDir::new().unwrap();

        create_file(tmp.path(), "file.md", b"# File");

        let symlink_path = tmp.path().join("cycle_link");
        #[cfg(unix)]
        {
            use std::os::unix::fs as unix_fs;
            let _ = unix_fs::symlink(tmp.path(), &symlink_path);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs as win_fs;
            let _ = win_fs::symlink_dir(tmp.path(), &symlink_path);
        }

        let results = scan_directory(tmp.path());
        assert_eq!(results.len(), 1);
        assert!(results[0].file_name().unwrap().to_str().unwrap() == "file.md");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_into_a_locked_folder_is_unreadable_and_a_dead_link_is_not() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = TempDir::new().unwrap();
        let locked = TempDir::new().unwrap();
        create_file(locked.path(), "notes.md", b"# Notes");
        let link = tmp.path().join("notes.md");
        symlink(locked.path().join("notes.md"), &link).unwrap();
        symlink(locked.path().join("gone.md"), tmp.path().join("gone.md")).unwrap();

        assert_eq!(scan_folder(tmp.path()).unreadable, Vec::<PathBuf>::new());

        fs::set_permissions(locked.path(), fs::Permissions::from_mode(0o000)).unwrap();
        // The superuser opens every folder, so nothing is locked for it.
        let is_locked = fs::metadata(&link).is_err();
        let scan = scan_folder(tmp.path());
        fs::set_permissions(locked.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(scan.unreadable.contains(&link), is_locked);
    }

    #[test]
    fn test_scan_ignores_file_symlinks() {
        let tmp = TempDir::new().unwrap();
        let external_tmp = TempDir::new().unwrap();

        // Create a file OUTSIDE the scan root
        let external_file = external_tmp.path().join("external.md");
        fs::File::create(&external_file)
            .unwrap()
            .write_all(b"# External")
            .unwrap();

        // Create a symlink INSIDE the scan root pointing to the external file
        let symlink_path = tmp.path().join("symlink.md");
        #[cfg(unix)]
        {
            use std::os::unix::fs as unix_fs;
            let _ = unix_fs::symlink(&external_file, &symlink_path);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs as win_fs;
            let _ = win_fs::symlink_file(&external_file, &symlink_path);
        }

        // Scan should NOT include the symlink to the external file
        let results = scan_directory(tmp.path());
        assert_eq!(
            results.len(),
            0,
            "symlink to external file should not be scanned"
        );
    }

    #[test]
    fn test_is_reserved_ingest_root_true() {
        let tmp = TempDir::new().unwrap();
        let pages_path = tmp.path().join("pages");
        fs::create_dir(&pages_path).unwrap();

        assert!(is_reserved_ingest_root(&pages_path, &pages_path));
    }

    #[test]
    fn test_is_reserved_ingest_root_false() {
        let tmp = TempDir::new().unwrap();
        let pages_path = tmp.path().join("pages");
        let other_path = tmp.path().join("other");

        fs::create_dir(&pages_path).unwrap();
        fs::create_dir(&other_path).unwrap();

        assert!(!is_reserved_ingest_root(&other_path, &pages_path));
    }

    #[test]
    fn file_to_documents_markdown_stamps_folder_provenance_and_hash() {
        let tmp = TempDir::new().unwrap();
        let path = create_file(
            tmp.path(),
            "linked.md",
            b"---\ntags:\n  - project\n---\n\n# Linked\n\nThis note points at [[Other Note]] and contains enough useful text for ingestion.",
        );

        let outcome = file_to_documents("src1", &path, Some(tmp.path()));
        let docs = match outcome {
            FileOutcome::Ingested(docs) => docs,
            other => panic!("expected markdown ingest, got {other:?}"),
        };

        assert!(!docs.is_empty());
        let hash = docs[0].content_hash.clone().expect("content_hash");
        assert_eq!(hash.len(), 64);
        for doc in docs {
            assert_eq!(doc.source, "memory");
            assert_eq!(doc.source_agent.as_deref(), Some("folder"));
            assert_eq!(doc.content_hash.as_deref(), Some(hash.as_str()));
            assert!(doc.source_id.starts_with("src1::"));
            assert!(doc.source_id.contains("linked.md"));
            assert_eq!(
                doc.metadata.get("extension").map(String::as_str),
                Some("md")
            );
        }
    }

    #[test]
    fn file_to_documents_text_decodes_utf16_and_latin1_without_loss() {
        let tmp = TempDir::new().unwrap();
        let utf16_path = tmp.path().join("utf16.txt");
        let mut utf16_bytes = vec![0xFF, 0xFE];
        for unit in "Café résumé from UTF-16 text with enough meaningful words for ingestion."
            .encode_utf16()
        {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&utf16_path, utf16_bytes).unwrap();

        let latin1_path = create_file(
            tmp.path(),
            "latin1.txt",
            b"Caf\xe9 r\xe9sum\xe9 from latin1 text with enough meaningful words for ingestion.",
        );

        for path in [&utf16_path, &latin1_path] {
            let docs = match file_to_documents("src1", path, None) {
                FileOutcome::Ingested(docs) => docs,
                other => panic!("expected text ingest for {path:?}, got {other:?}"),
            };
            assert_eq!(docs.len(), 1);
            assert!(docs[0].content.contains("Café résumé"));
            assert_eq!(docs[0].source_agent.as_deref(), Some("folder"));
            assert!(docs[0].content_hash.is_some());
            assert_eq!(
                docs[0].metadata.get("extension").map(String::as_str),
                Some("txt")
            );
        }
    }

    #[test]
    fn file_to_documents_reads_east_asian_encodings() {
        let tmp = TempDir::new().unwrap();
        let traditional = "會議記錄：我們決定下週二開始測試新的資料庫，並且請小美準備報告。";
        let mixed = "Meeting notes for the Taipei launch: 請小美準備報告 before Tuesday.";
        let simplified = "会议记录：我们决定下周二开始测试新的数据库，并且请小美准备报告。";
        let japanese = "会議の記録です。来週の火曜日に新しいデータベースのテストを始めます。";
        for (name, encoding, text) in [
            ("big5.txt", encoding_rs::BIG5, traditional),
            ("big5.md", encoding_rs::BIG5, traditional),
            ("mixed-big5.txt", encoding_rs::BIG5, mixed),
            ("gbk.txt", encoding_rs::GBK, simplified),
            ("sjis.txt", encoding_rs::SHIFT_JIS, japanese),
        ] {
            let (bytes, _, unmappable) = encoding.encode(text);
            assert!(!unmappable, "{name}");
            let path = create_file(tmp.path(), name, &bytes);
            match file_to_documents("src1", &path, None) {
                FileOutcome::Ingested(docs) => {
                    assert!(
                        docs[0].content.contains(text),
                        "{name}: {}",
                        docs[0].content
                    )
                }
                other => panic!("expected {name} to be read, got {other:?}"),
            }
        }
    }

    #[test]
    fn western_text_with_a_few_symbols_stays_western() {
        for text in [
            "The ticket costs £50 at the door.",
            "A hair is 25 µm wide and weighs 50 µg.",
            "Cut it to ±5 mm, then add ½ cup.",
            "Café résumé, naïve façade, señor.",
            "“Größe” – über alles…",
            "Notes\n————————\nDon’t forget the milk.\n••••\n",
        ] {
            let (bytes, _, unmappable) = encoding_rs::WINDOWS_1252.encode(text);
            assert!(!unmappable, "{text}");
            assert_eq!(decode_text_bytes(&bytes), text);
        }
    }

    #[test]
    fn file_to_documents_reads_utf16_without_a_mark_and_refuses_binary() {
        let tmp = TempDir::new().unwrap();
        let text = "Plain UTF-16 text without a byte order mark, with enough words to keep.";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let path = create_file(tmp.path(), "utf16.txt", &bytes);
        match file_to_documents("src1", &path, None) {
            FileOutcome::Ingested(docs) => assert_eq!(docs[0].content, text),
            other => panic!("expected utf-16 text, got {other:?}"),
        }

        let line = "INFO started the server on this computer\n";
        for (name, log) in [
            (
                "colored.txt",
                format!("\u{1B}[32m{line}\u{1B}[0m").repeat(20),
            ),
            (
                "fields.txt",
                format!("8=FIX.4.4\u{01}35=A\u{01}58={line}").repeat(20),
            ),
            ("padded.txt", "\0".repeat(64) + &line.repeat(100)),
        ] {
            let path = create_file(tmp.path(), name, log.as_bytes());
            match file_to_documents("src1", &path, None) {
                FileOutcome::Ingested(docs) => {
                    assert!(docs[0].content.contains(line.trim()), "{name}")
                }
                other => panic!("expected {name} to be read, got {other:?}"),
            }
        }

        // A fixed pseudo-random run, like a compressed file, and a sparse one.
        let mut state = 0x2545_F491u32;
        let noise: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                (state >> 24) as u8
            })
            .collect();
        let mut sparse = b"header with a few plain words in it".to_vec();
        sparse.extend([0u8; 400]);
        for (name, bytes) in [("noise.md", &noise), ("sparse.txt", &sparse)] {
            let path = create_file(tmp.path(), name, bytes);
            assert!(
                matches!(file_to_documents("src1", &path, None), FileOutcome::NotRead(reason) if reason.contains("not readable as text")),
                "{name}"
            );
        }
    }

    #[test]
    fn file_to_documents_pdf_extracts_text_from_valid_tiny_pdf() {
        let tmp = TempDir::new().unwrap();
        let path = create_file(tmp.path(), "tiny.pdf", &tiny_text_pdf());

        let docs = match file_to_documents("src1", &path, None) {
            FileOutcome::Ingested(docs) => docs,
            other => panic!("expected pdf ingest, got {other:?}"),
        };

        assert_eq!(docs.len(), 1);
        assert!(docs[0].content.contains("Wenlan tiny PDF text"));
        assert_eq!(docs[0].source, "memory");
        assert_eq!(docs[0].source_agent.as_deref(), Some("folder"));
        assert!(docs[0].content_hash.is_some());
        assert_eq!(
            docs[0].metadata.get("extension").map(String::as_str),
            Some("pdf")
        );
    }

    #[test]
    fn file_to_documents_image_only_pdf_is_skipped_with_detail() {
        let tmp = TempDir::new().unwrap();
        let path = create_file(tmp.path(), "image-only.pdf", &image_only_pdf());

        match file_to_documents("src1", &path, None) {
            FileOutcome::Skipped(reason) => {
                assert!(reason.contains("no extractable text") || reason.contains("too short"));
            }
            other => panic!("expected skipped image-only pdf, got {other:?}"),
        }
    }

    #[test]
    fn file_to_documents_admits_one_paragraph_chinese_markdown() {
        let tmp = TempDir::new().unwrap();
        let path = create_file(
            tmp.path(),
            "chinese-note.md",
            "今天下午我們決定採用新的檔案管理方案，並且會在下週開始逐步導入到所有專案中，同時也會準備教學文件給團隊成員參考使用。"
                .as_bytes(),
        );

        match file_to_documents("src1", &path, Some(tmp.path())) {
            FileOutcome::Ingested(docs) => assert!(!docs.is_empty()),
            FileOutcome::Skipped(reason) => {
                panic!("one-paragraph Chinese note should not be skipped as too short: {reason}")
            }
            other => panic!("expected ingest, got {other:?}"),
        }
    }

    #[test]
    fn file_to_documents_admits_twelve_char_chinese_note() {
        // 12 CJK chars -> ceil(12/2) = 6 words (>= MIN_EXTRACTED_WORDS 5), and
        // weighted 2-per-char -> 24 non-whitespace chars (>= the 20 floor).
        // Un-weighted, 12 raw chars would fail that second floor even though
        // the word count already clears it -- the CJK weighting is what
        // admits this file.
        let tmp = TempDir::new().unwrap();
        let path = create_file(
            tmp.path(),
            "short-note.md",
            "今天天氣非常晴朗真好啊耶".as_bytes(),
        );

        match file_to_documents("src1", &path, Some(tmp.path())) {
            FileOutcome::Ingested(docs) => assert!(!docs.is_empty()),
            FileOutcome::Skipped(reason) => {
                panic!("12-char Chinese note should not be skipped as too short: {reason}")
            }
            other => panic!("expected ingest, got {other:?}"),
        }
    }

    #[test]
    fn file_to_documents_skips_three_char_chinese_file() {
        // 3 CJK chars -> ceil(3/2) = 2 words, below MIN_EXTRACTED_WORDS (5).
        // CJK fairness must not disable the floor entirely.
        let tmp = TempDir::new().unwrap();
        let path = create_file(tmp.path(), "too-short.md", "你好嗎".as_bytes());

        match file_to_documents("src1", &path, Some(tmp.path())) {
            FileOutcome::Skipped(reason) => assert!(
                reason.contains("too short"),
                "expected a too-short skip, got: {reason}"
            ),
            other => panic!("expected skip for 3-char CJK file, got {other:?}"),
        }
    }

    #[test]
    fn file_to_documents_truncated_pdf_returns_error() {
        let tmp = TempDir::new().unwrap();
        let path = create_file(
            tmp.path(),
            "truncated.pdf",
            b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog",
        );

        match file_to_documents("src1", &path, None) {
            FileOutcome::Error(detail) => assert!(detail.contains("pdf")),
            other => panic!("expected pdf error, got {other:?}"),
        }
    }

    /// A valid one-page PDF whose content stream draws the given text via `Tj`.
    /// With `None`, the page has an empty content stream (no text operators) —
    /// the "image-only / no extractable text" case (no OCR in v1). Generated
    /// with lopdf so the xref/trailer are byte-correct and pdf_extract parses it.
    pub(crate) fn build_pdf(text: Option<&str>) -> Vec<u8> {
        use lopdf::content::{Content, Operation};
        use lopdf::{dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();

        let font_id = doc.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
        });
        let resources_id = doc.add_object(dictionary! {
            "Font" => dictionary! { "F1" => font_id },
        });

        let operations = match text {
            Some(t) => vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![20.into(), 100.into()]),
                Operation::new("Tj", vec![Object::string_literal(t)]),
                Operation::new("ET", vec![]),
            ],
            None => Vec::new(),
        };
        let content = Content { operations };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));

        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => resources_id,
            "MediaBox" => vec![0.into(), 0.into(), 300.into(), 144.into()],
        });

        let pages = dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        };
        doc.objects.insert(pages_id, Object::Dictionary(pages));

        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);

        let mut buf = Vec::new();
        doc.save_to(&mut buf).unwrap();
        buf
    }

    fn tiny_text_pdf() -> Vec<u8> {
        build_pdf(Some(
            "Wenlan tiny PDF text has enough useful words for folder ingestion.",
        ))
    }

    fn image_only_pdf() -> Vec<u8> {
        build_pdf(None)
    }

    fn create_file(dir: &Path, name: &str, content: &[u8]) -> PathBuf {
        let path = dir.join(name);
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(content).unwrap();
        path
    }

    /// Plan and apply [`plan_form_font_scoping`]; returns the forms rewritten.
    fn scope_form_font_names(doc: &mut lopdf::Document) -> usize {
        let rewrites = plan_form_font_scoping(doc);
        let count = rewrites.len();
        apply_form_font_scoping(doc, rewrites);
        count
    }

    /// The `Tf` font-name operands of a form's content stream, in order.
    fn form_tf_names(doc: &lopdf::Document, form: lopdf::ObjectId) -> Vec<Vec<u8>> {
        let stream = doc.get_object(form).unwrap().as_stream().unwrap();
        let content =
            lopdf::content::Content::decode(&stream.get_plain_content().unwrap()).unwrap();
        content
            .operations
            .iter()
            .filter(|op| op.operator == "Tf")
            .map(|op| op.operands[0].as_name().unwrap().to_vec())
            .collect()
    }

    /// The font keys of a form's own `/Resources /Font` dictionary.
    fn form_font_keys(doc: &lopdf::Document, form: lopdf::ObjectId) -> Vec<Vec<u8>> {
        let stream = doc.get_object(form).unwrap().as_stream().unwrap();
        let (_, resources) = doc
            .dereference(stream.dict.get(b"Resources").unwrap())
            .unwrap();
        let (_, fonts) = doc
            .dereference(resources.as_dict().unwrap().get(b"Font").unwrap())
            .unwrap();
        fonts
            .as_dict()
            .unwrap()
            .iter()
            .map(|(k, _)| k.clone())
            .collect()
    }

    /// A page whose `/F1` is Helvetica draws two forms: one binds its own `/F1`
    /// to Symbol (must be renamed), the other reuses the page's very font
    /// dictionary object (must be left byte-for-byte alone).
    #[test]
    fn scope_form_font_names_renames_only_forms_with_their_own_fonts() {
        use lopdf::content::{Content, Operation};
        use lopdf::{dictionary, Document, Object, Stream};

        let draw_f1 = || {
            Content {
                operations: vec![
                    Operation::new("BT", vec![]),
                    Operation::new("Tf", vec!["F1".into(), 12.into()]),
                    Operation::new("Tj", vec![Object::string_literal("abg")]),
                    Operation::new("ET", vec![]),
                ],
            }
            .encode()
            .unwrap()
        };

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let helvetica = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
        });
        let symbol = doc.add_object(dictionary! {
            "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Symbol",
        });
        let page_fonts = doc.add_object(dictionary! { "F1" => helvetica });
        let form_dict = |fonts: Object| {
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "BBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
                "Resources" => dictionary! { "Font" => fonts },
            }
        };
        let own = doc.add_object(Stream::new(
            form_dict(Object::Dictionary(dictionary! { "F1" => symbol })),
            draw_f1(),
        ));
        let shared = doc.add_object(Stream::new(
            form_dict(Object::Reference(page_fonts)),
            draw_f1(),
        ));
        let content = doc.add_object(Stream::new(dictionary! {}, draw_f1()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content,
            "Resources" => dictionary! {
                "Font" => page_fonts,
                "XObject" => dictionary! { "Own" => own, "Shared" => shared },
            },
            "MediaBox" => vec![0.into(), 0.into(), 100.into(), 100.into()],
        });
        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1,
            }),
        );
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        let shared_before = doc.get_object(shared).unwrap().clone();

        assert_eq!(scope_form_font_names(&mut doc), 1);

        let alias = format!("F1_wl{}_{}", own.0, own.1).into_bytes();
        assert_eq!(form_tf_names(&doc, own), vec![alias.clone()]);
        let own_keys = form_font_keys(&doc, own);
        assert!(own_keys.contains(&alias), "alias missing: {own_keys:?}");
        let own_stream = doc.get_object(own).unwrap().as_stream().unwrap();
        let own_fonts = own_stream
            .dict
            .get(b"Resources")
            .and_then(Object::as_dict)
            .and_then(|r| r.get(b"Font"))
            .and_then(Object::as_dict)
            .unwrap();
        assert_eq!(
            own_fonts.get(&alias).unwrap().as_reference().unwrap(),
            symbol,
            "the alias must point at the form's own font"
        );

        assert_eq!(
            format!("{:?}", doc.get_object(shared).unwrap()),
            format!("{shared_before:?}"),
            "a form sharing the page's font dictionary must be left untouched"
        );
        assert_eq!(form_tf_names(&doc, shared), vec![b"F1".to_vec()]);
        assert_eq!(
            doc.get_dictionary(page_fonts).unwrap().iter().count(),
            1,
            "the shared page font dictionary must not be mutated"
        );
    }
}
