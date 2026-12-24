//! Bake the bundled icon dictionary into sorted, read-only slices. Opening
//! the explorer should touch only the names and pictures it actually needs.
use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

fn main() {
    let input = "assets/material-icons.json";
    println!("cargo:rerun-if-changed={input}");
    let mut tables: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_slice(&fs::read(input).expect("read bundled icon table"))
            .expect("parse bundled icon table");
    // The lookup folds file names and extensions, while folder names stay exact.
    for name in ["files", "exts"] {
        let entries = tables.get_mut(name).unwrap();
        *entries = std::mem::take(entries)
            .into_iter()
            .map(|(key, icon)| (key.to_lowercase(), icon))
            .collect();
    }
    let mut code = String::new();
    for name in ["files", "exts", "folders", "svgs"] {
        let entries: Vec<_> = tables[name]
            .iter()
            .filter(|(_, value)| name == "svgs" || tables["svgs"].contains_key(*value))
            .collect();
        let id = name.to_ascii_uppercase();
        writeln!(code, "static {id}: &[(&str, &str)] = &{entries:?};").unwrap();
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("icons.rs");
    fs::write(output, code).expect("write icon tables");
}
