// SPDX-License-Identifier: Apache-2.0
//! Bounded, local-only thumbnails for plugin manifest icons.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Component, Path};
use std::sync::Mutex;

use base64::Engine;
use image::{ImageFormat, ImageReader};
use sha2::{Digest, Sha256};

use crate::rulesync_apply::{FileRoot, Snapshot};

const MAX_INPUT: usize = 1024 * 1024;
const MAX_DIMENSION: u32 = 2048;
// More than three device pixels per CSS pixel at the 36px directory size.
const ICON_SIZE: u32 = 128;
const MAX_OUTPUT: usize = 64 * 1024;

pub(super) fn icon_png(
    root: &FileRoot,
    package: &Path,
    interface: &serde_json::Value,
) -> Option<String> {
    let package = package.strip_prefix(root.path()).ok()?;
    if package.as_os_str().is_empty()
        || !package
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let candidates =
        ["logo", "composerIcon"].map(|key| interface.get(key).and_then(|v| v.as_str()));
    from_folder(root, package, candidates)
}

// Some Claude packages ship their mark without declaring an interface.
// Only try the package's own name or logo in its assets folder. Never
// enumerate unrelated artwork such as banners, screenshots or sponsors.
pub(super) fn package_mark(root: &FileRoot, version: &Path, name: &str) -> Option<String> {
    let package = version.strip_prefix(root.path()).ok()?;
    let mut title = name.to_owned();
    title.get_mut(..1)?.make_ascii_uppercase();
    for stem in [name, &title, &format!("{name}-logo"), "logo"] {
        let png = format!("./assets/{stem}.png");
        let svg = format!("./assets/{stem}.svg");
        if let Some(mark) = from_folder(root, package, [Some(&png), Some(&svg)]) {
            return Some(mark);
        }
    }
    None
}

fn read(root: &FileRoot, path: &Path, max: usize) -> Option<Vec<u8>> {
    if root.file_stamp(path).ok()??.1 > max as u64 {
        return None;
    }
    let Snapshot::File { bytes, .. } = root.read_personal_file(path, false).ok()? else {
        return None;
    };
    (bytes.len() <= max).then_some(bytes)
}

fn from_folder(root: &FileRoot, package: &Path, candidates: [Option<&str>; 2]) -> Option<String> {
    for path in candidates.into_iter().flatten().filter_map(local_artwork) {
        if let Some(png) =
            read(root, &package.join(path), MAX_INPUT).and_then(|bytes| thumbnail(path, &bytes))
        {
            return Some(png);
        }
    }
    None
}

#[derive(serde::Deserialize)]
struct SkillManifest {
    interface: SkillArt,
}
#[derive(serde::Deserialize)]
struct SkillArt {
    icon_large: Option<String>,
    icon_small: Option<String>,
}

impl SkillArt {
    fn candidates(&self) -> [Option<&str>; 2] {
        [self.icon_large.as_deref(), self.icon_small.as_deref()]
    }
}

const SKILL_METADATA: &str = "agents/openai.yaml";
const MAX_METADATA: usize = 16 * 1024;

pub(super) fn bundled(root: &FileRoot, skill: &Path) -> Option<String> {
    let folder = skill.strip_prefix(root.path()).ok()?;
    let bytes = read(root, &folder.join(SKILL_METADATA), MAX_METADATA)?;
    let manifest: SkillManifest = serde_yaml::from_slice(&bytes).ok()?;
    from_folder(root, folder, manifest.interface.candidates())
}

// Only assets already in the held skill are eligible. Never resolve a path from
// the skill against the host filesystem or another skill with a similar name.
pub(super) fn held(files: &BTreeMap<String, Vec<u8>>) -> Option<String> {
    let yaml = files.get(SKILL_METADATA)?;
    if yaml.len() > MAX_METADATA {
        return None;
    }
    let manifest: SkillManifest = serde_yaml::from_slice(yaml).ok()?;
    let icon = manifest
        .interface
        .candidates()
        .into_iter()
        .flatten()
        .filter_map(local_artwork)
        .find_map(|path| thumbnail(path, files.get(path.to_str()?)?));
    icon
}

fn thumbnail(path: &Path, bytes: &[u8]) -> Option<String> {
    if bytes.len() > MAX_INPUT {
        return None;
    }
    // Recheck ownership, contents and size on every scan. Reuse only the
    // rasterization of identical bytes in the same format. Keep no paths or
    // source files, and retain at most one catalog's worth of thumbnails.
    type Thumbnails = BTreeMap<(bool, [u8; 32]), Option<String>>;
    static THUMBNAILS: Mutex<Thumbnails> = Mutex::new(BTreeMap::new());
    let svg = path.extension().is_some_and(|ext| ext == "svg");
    let key = (svg, Sha256::digest(bytes).into());
    if let Some(hit) = THUMBNAILS
        .lock()
        .ok()
        .and_then(|map| map.get(&key).cloned())
    {
        return hit;
    }
    let png = render_thumbnail(svg, bytes);
    if let Ok(mut map) = THUMBNAILS.lock() {
        if map.len() >= super::MAX_SKILLS {
            map.clear();
        }
        map.insert(key, png.clone());
    }
    png
}

fn render_thumbnail(svg: bool, bytes: &[u8]) -> Option<String> {
    if svg {
        if let Some(png) = render_mark(bytes).filter(|png| png.len() <= MAX_OUTPUT) {
            return Some(base64::engine::general_purpose::STANDARD.encode(png));
        }
        return None;
    }
    if !static_png(bytes) {
        return None;
    }
    let reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let Ok((width, height)) = reader.into_dimensions() else {
        return None;
    };
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let Ok(decoded) = reader.decode() else {
        return None;
    };
    // Keep small originals native. Retry noisy artwork within the same byte budget.
    for size in [ICON_SIZE, 96] {
        let mut output = Cursor::new(Vec::new());
        let resized;
        let image = if width.max(height) > size {
            resized = decoded.resize(size, size, image::imageops::FilterType::Lanczos3);
            &resized
        } else {
            &decoded
        };
        image.write_to(&mut output, ImageFormat::Png).ok()?;
        let output = output.into_inner();
        if output.len() <= MAX_OUTPUT {
            return Some(base64::engine::general_purpose::STANDARD.encode(output));
        }
    }
    None
}

// Render only basic vector marks. No scripts, text, embedded images, filters,
// foreign content or file references may leave the cache or reach the browser.
fn render_mark(bytes: &[u8]) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    if bytes.len() > 64 * 1024 {
        return None;
    }
    let doc = usvg::roxmltree::Document::parse_with_options(
        std::str::from_utf8(bytes).ok()?,
        usvg::roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 512,
            ..Default::default()
        },
    )
    .ok()?;
    for node in doc.descendants().filter(|node| node.is_element()) {
        if !matches!(
            node.tag_name().name(),
            "svg"
                | "g"
                | "path"
                | "rect"
                | "circle"
                | "ellipse"
                | "polygon"
                | "polyline"
                | "line"
                | "defs"
                | "linearGradient"
                | "radialGradient"
                | "stop"
                | "title"
                | "desc"
        ) || node.attributes().any(|a| {
            a.name().starts_with("on") || matches!(a.name(), "href" | "style" | "stroke-dasharray")
        }) {
            return None;
        }
    }
    let options = usvg::Options {
        max_depth: 16,
        ..Default::default()
    };
    let mut resolvers = usvg::Resolvers::default();
    resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_xmltree(&doc, &options, &resolvers).ok()?;
    let size = tree.size();
    let edge = ICON_SIZE as f32;
    let scale = edge / size.width().max(size.height());
    let mut image = tiny_skia::Pixmap::new(ICON_SIZE, ICON_SIZE)?;
    let transform = tiny_skia::Transform::from_scale(scale, scale).post_translate(
        (edge - size.width() * scale) * 0.5,
        (edge - size.height() * scale) * 0.5,
    );
    resvg::render(&tree, transform, &mut image.as_mut());
    if image.pixels().iter().all(|px| px.alpha() == 0) {
        return None;
    }
    image.encode_png().ok()
}

fn local_artwork(value: &str) -> Option<&Path> {
    let relative = value.strip_prefix("./")?;
    if relative.is_empty()
        || relative.len() > 512
        || !relative.is_ascii()
        || relative.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
        || !(relative.ends_with(".png") || relative.ends_with(".svg"))
    {
        return None;
    }
    Some(Path::new(relative))
}

// Walk chunks before decoding so animated PNGs cannot be interpreted as static icons.
fn static_png(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return false;
    }
    let mut offset = 8usize;
    while let Some(header) = bytes.get(offset..offset.saturating_add(8)) {
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let Some(end) = offset.checked_add(12).and_then(|n| n.checked_add(len)) else {
            return false;
        };
        if end > bytes.len()
            || &header[4..8] == b"acTL"
            || &header[4..8] == b"fcTL"
            || &header[4..8] == b"fdAT"
        {
            return false;
        }
        if &header[4..8] == b"IEND" {
            return len == 0 && end == bytes.len();
        }
        offset = end;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn reencodes_a_local_png_and_rejects_invalid_paths_and_content() {
        let temp = tempfile::tempdir().unwrap();
        let root_path = fs::canonicalize(temp.path()).unwrap();
        let package = root_path.join("market/plugin/1");
        fs::create_dir_all(&package).unwrap();
        image::RgbaImage::from_pixel(256, 64, image::Rgba([12, 34, 56, 255]))
            .save(package.join("icon.png"))
            .unwrap();
        let root = FileRoot::open(&root_path).unwrap();
        let result = icon_png(&root, &package, &serde_json::json!({"logo":"./icon.png"})).unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(result)
            .unwrap();
        let image = image::load_from_memory(&decoded).unwrap();
        assert_eq!((image.width(), image.height()), (128, 32));
        image::RgbaImage::from_pixel(32, 32, image::Rgba([12, 34, 56, 255]))
            .save(package.join("small.png"))
            .unwrap();
        let small = icon_png(&root, &package, &serde_json::json!({"logo":"./small.png"})).unwrap();
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(small)
            .unwrap();
        assert_eq!(image::load_from_memory(&decoded).unwrap().width(), 32);
        for path in [
            "../icon.png",
            "./../icon.png",
            "./a//icon.png",
            "./a/./icon.png",
            "https://example.com/x.png",
            "./icon.gif",
            "./icon\\x.png",
        ] {
            assert!(
                icon_png(&root, &package, &serde_json::json!({"logo":path})).is_none(),
                "{path}"
            );
        }
        fs::write(package.join("invalid.png"), b"not png").unwrap();
        assert!(icon_png(
            &root,
            &package,
            &serde_json::json!({"logo":"./invalid.png"})
        )
        .is_none());
        assert!(!static_png(b"\x89PNG\r\n\x1a\n\0\0\0\0acTL\0\0\0\0"));
    }

    #[test]
    fn skill_icons_are_confined_to_their_own_assets() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap();
        let root = FileRoot::open(&path).unwrap();
        let skill = path.join("market/pack/1/skills/brief");
        fs::create_dir_all(skill.join("agents")).unwrap();
        let art = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
        let metadata = b"interface:\n  icon_large: ./mark.svg\n";
        fs::write(skill.join(SKILL_METADATA), metadata).unwrap();
        fs::write(skill.join("mark.svg"), art).unwrap();
        let mut files = std::collections::BTreeMap::from([
            (SKILL_METADATA.to_owned(), metadata.to_vec()),
            ("mark.svg".to_owned(), art.to_vec()),
        ]);
        let png = held(&files).unwrap();
        assert_eq!(bundled(&root, &skill), Some(png));
        // A warm thumbnail never substitutes for the current file.
        assert!(thumbnail(Path::new("mark.png"), art).is_none());
        fs::write(skill.join("mark.svg"), b"no longer an icon").unwrap();
        assert!(bundled(&root, &skill).is_none());
        files.insert(
            SKILL_METADATA.to_owned(),
            b"interface:\n  icon_large: ../mark.svg".to_vec(),
        );
        assert!(held(&files).is_none());
    }

    #[test]
    fn svg_marks_become_png_without_scripts_files_or_embedded_images() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap();
        let root = FileRoot::open(&path).unwrap();
        let package = path.join("market/name/version");
        fs::create_dir_all(&package).unwrap();
        let load = |body: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10">{body}</svg>"#
            );
            fs::write(package.join("icon.svg"), svg).unwrap();
            icon_png(&root, &package, &serde_json::json!({"logo":"./icon.svg"}))
        };
        let thumbnail = load(r#"<path d="M0 0H10V10H0Z" fill="red"/>"#).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(thumbnail)
            .unwrap();
        assert!(static_png(&bytes));
        assert_eq!(image::load_from_memory(&bytes).unwrap().width(), 128);
        assert_eq!(
            image::load_from_memory(&bytes)
                .unwrap()
                .to_rgba8()
                .get_pixel(32, 32)
                .0,
            [255, 0, 0, 255]
        );
        for body in [
            r#"<image href="file:///private.png"/>"#,
            r#"<image href="data:image/png;base64,AAAA"/>"#,
            "<script/>",
            "<use/>",
            "<filter/>",
            "<path onload='bad()'/>",
        ] {
            assert!(load(body).is_none());
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_and_hardlinks() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root_path = fs::canonicalize(temp.path()).unwrap();
        let package = root_path.join("package");
        fs::create_dir(&package).unwrap();
        image::RgbaImage::new(1, 1)
            .save(package.join("real.png"))
            .unwrap();
        symlink(package.join("real.png"), package.join("sym.png")).unwrap();
        fs::hard_link(package.join("real.png"), package.join("hard.png")).unwrap();
        let root = FileRoot::open(&root_path).unwrap();
        for name in ["sym.png", "hard.png", "real.png"] {
            assert!(icon_png(
                &root,
                &package,
                &serde_json::json!({"logo":format!("./{name}")})
            )
            .is_none());
        }
    }
}
