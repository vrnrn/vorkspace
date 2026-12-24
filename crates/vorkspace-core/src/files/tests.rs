use super::*;

fn tmp() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn ignored_names(entries: &[DirEntry]) -> Vec<String> {
    entries
        .iter()
        .filter(|e| e.ignored)
        .map(|e| e.name.clone())
        .collect()
}

fn is_ignored(project: &Path, dir: &Path, name: &str) -> bool {
    ignored_names(&list_dir(project, dir).unwrap())
        .iter()
        .any(|n| n == name)
}

#[test]
fn list_dir_sorts_numbered_names_naturally_with_folders_first() {
    let dir = tmp();
    for name in [
        "chapter-100.md",
        "chapter-11.md",
        "chapter-09.md",
        "chapter-10.md",
        "Chapter-2.md",
        ".DS_Store",
    ] {
        std::fs::write(dir.path().join(name), "").unwrap();
    }
    for name in ["volume-10", "volume-2"] {
        std::fs::create_dir(dir.path().join(name)).unwrap();
    }
    let entries = list_dir(dir.path(), dir.path()).unwrap();
    let names: Vec<_> = entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "volume-2",
            "volume-10",
            "Chapter-2.md",
            "chapter-09.md",
            "chapter-10.md",
            "chapter-11.md",
            "chapter-100.md",
        ]
    );
    assert!(entries[0].is_dir && !entries[2].is_dir);
    assert_eq!(entries[0].path, path_to_js(&dir.path().join("volume-2")));
}

#[test]
fn natural_name_sort_handles_multiple_and_large_numbers() {
    let mut names = [
        "part-2-chapter-10",
        "part-10-chapter-1",
        "part-2-chapter-2",
        "part-2-chapter-999999999999999999999999999999",
    ];
    names.sort_by(|a, b| compare_natural_names(a, b));
    assert_eq!(
        names,
        [
            "part-2-chapter-2",
            "part-2-chapter-10",
            "part-2-chapter-999999999999999999999999999999",
            "part-10-chapter-1",
        ]
    );
}

#[test]
fn list_dir_respects_anchored_patterns_and_negation() {
    let dir = tmp();
    let dir = dir.path();
    std::fs::create_dir(dir.join(".git")).unwrap();
    std::fs::write(
        dir.join(".gitignore"),
        "*.zzlog\n!keep.zzlog\n/zz-dist\nzz-build/\nnested/*.zztmp\n",
    )
    .unwrap();
    std::fs::write(dir.join("a.zzlog"), "x\n").unwrap();
    std::fs::write(dir.join("keep.zzlog"), "x\n").unwrap();
    std::fs::write(dir.join("zz-build"), "x\n").unwrap();
    std::fs::create_dir_all(dir.join("zz-dist")).unwrap();
    std::fs::create_dir_all(dir.join("src").join("zz-dist")).unwrap();
    std::fs::create_dir_all(dir.join("nested")).unwrap();
    std::fs::write(dir.join("nested").join("x.zztmp"), "x\n").unwrap();
    std::fs::write(dir.join("nested").join("x.txt"), "x\n").unwrap();

    assert!(is_ignored(dir, dir, ".git"));
    assert!(is_ignored(dir, dir, "a.zzlog"));
    assert!(!is_ignored(dir, dir, "keep.zzlog"));
    assert!(is_ignored(dir, dir, "zz-dist"));
    assert!(!is_ignored(dir, &dir.join("src"), "zz-dist"));
    assert!(!is_ignored(dir, dir, "zz-build"));
    assert!(is_ignored(dir, &dir.join("nested"), "x.zztmp"));
    assert!(!is_ignored(dir, &dir.join("nested"), "x.txt"));
}

#[test]
fn list_dir_marks_excluded_files_in_an_ordinary_directory() {
    let dir = tmp();
    let dir = dir.path();
    std::fs::write(dir.join(".gitignore"), "secret.txt\n*.log\n").unwrap();
    std::fs::write(dir.join("secret.txt"), "x\n").unwrap();
    std::fs::write(dir.join("a.log"), "x\n").unwrap();
    std::fs::write(dir.join("app.ts"), "x\n").unwrap();
    let mut ignored = ignored_names(&list_dir(dir, dir).unwrap());
    ignored.sort_unstable();
    assert_eq!(ignored, vec!["a.log", "secret.txt"]);
}

#[test]
fn list_dir_reports_missing_folder() {
    let dir = tmp();
    let missing = dir.path().join("gone");
    assert!(list_dir(&missing, &missing)
        .unwrap_err()
        .starts_with(&missing.display().to_string()));
}
