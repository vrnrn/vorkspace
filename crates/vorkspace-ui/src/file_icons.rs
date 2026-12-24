//! File-type icons: the Material Icon Theme lookup, from the
//! react-material-icon-theme 1.2.0 tables (scripts/assets/generate-material-icons.mjs).
use std::borrow::Cow;
use vorkui::{AnyElement, img, prelude::*, px};

include!(concat!(env!("OUT_DIR"), "/icons.rs"));

fn lookup(entries: &'static [(&str, &str)], name: &str) -> Option<&'static str> {
    entries
        .binary_search_by_key(&name, |(key, _)| *key)
        .ok()
        .map(|i| entries[i].1)
}

/// The package matches the whole lowercased name, then each compound suffix
/// (`d.ts`, then `ts`).
pub(crate) fn file_icon_name(name: &str) -> &'static str {
    let key = if name
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.to_lowercase())
    };
    if let Some(icon) = lookup(FILES, &key) {
        return icon;
    }
    let name = key.strip_prefix('.').unwrap_or(&key);
    for (dot, _) in name.match_indices('.') {
        if let Some(icon) = lookup(EXTS, &name[dot + 1..]) {
            return icon;
        }
    }
    "file"
}
/// `getFolderIcon` with the specific theme, never as a root.
fn folder_icon_name(name: &str, open: bool) -> Cow<'static, str> {
    let base = lookup(FOLDERS, name).unwrap_or("folder");
    if open {
        if base != "folder" {
            let icon = format!("{base}-open");
            if lookup(SVGS, &icon).is_some() {
                return Cow::Owned(icon);
            }
        }
        Cow::Borrowed("folder-open")
    } else {
        Cow::Borrowed(base)
    }
}
/// `mi/<icon>.svg` asset bytes.
pub fn svg(asset: &str) -> Option<&'static [u8]> {
    let name = asset.strip_prefix("mi/")?.strip_suffix(".svg")?;
    lookup(SVGS, name).map(str::as_bytes)
}
/// Colored, so drawn as an image rather than a monochrome SVG mask.
pub fn file_type_icon(name: &str, is_dir: bool, open: bool, side: f32) -> AnyElement {
    let icon = if is_dir {
        folder_icon_name(name, open)
    } else {
        Cow::Borrowed(file_icon_name(name))
    };
    img(format!("mi/{icon}.svg"))
        .size(px(side))
        .flex_shrink_0()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_then_compound_extensions_then_folders() {
        assert_eq!(file_icon_name("Package.JSON"), "nodejs");
        assert_eq!(file_icon_name("Cargo.toml"), "toml");
        assert_eq!(file_icon_name("main.rs"), "rust");
        assert_eq!(file_icon_name("CLAUDE.md"), "claude");
        assert_eq!(file_icon_name("syntax.tmLanguage"), "xml");
        assert_eq!(file_icon_name("index.d.ts"), "typescript-def");
        assert_eq!(file_icon_name(".index.d.ts"), "typescript-def");
        assert_eq!(file_icon_name(".rs"), "file");
        assert_eq!(
            file_icon_name("Instructions.md"),
            file_icon_name("unknown.md")
        );
        assert_eq!(
            file_icon_name("copilot.instructions.md"),
            file_icon_name("unknown.md")
        );
        assert_eq!(file_icon_name("no-extension"), "file");
        assert_eq!(folder_icon_name("src", false), "folder-src");
        assert_eq!(folder_icon_name("src", true), "folder-src-open");
        assert_eq!(folder_icon_name("migrations", false), "folder-migrations");
        assert_eq!(folder_icon_name("migrations", true), "folder-open");
        assert_eq!(folder_icon_name("deprecated", false), "folder");
        assert_eq!(folder_icon_name("zzz-unknown", true), "folder-open");
        for icon in ["rust", "file", "folder", "folder-open", "folder-src-open"] {
            assert!(svg(&format!("mi/{icon}.svg")).is_some(), "{icon}");
        }
    }
}
