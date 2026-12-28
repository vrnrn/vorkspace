use super::*;
use crate::{bot::Roster, store::Store};

fn bot(name: &str) -> Bot {
    Bot {
        name: name.into(),
        ..Roster::default().draft()
    }
}

#[test]
fn named_home_shares_files_and_leaves_user_instructions_alone() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("bots");
    let bot = bot("Sam");
    let owner = super::super::load_files(&root, &bot).unwrap();
    files::save(&root, &bot.id, "MEMORY.md", "Keep this memory.", None).unwrap();
    let home = ensure(&root, &bot).unwrap();
    assert_eq!(home, temp.path().join("bot-workspaces/Sam"));
    assert_eq!(
        home.canonicalize().unwrap(),
        Path::new(&owner.dir).canonicalize().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(home.join("MEMORY.md")).unwrap(),
        "Keep this memory."
    );
    std::fs::write(home.join("MEMORY.md"), "Edited outside Vorkspace.").unwrap();
    assert_eq!(
        super::super::load_files(&root, &bot).unwrap().memory,
        "Edited outside Vorkspace."
    );
    std::fs::write(home.join("AGENTS.md"), "My custom instructions.").unwrap();
    assert_eq!(ensure(&root, &bot).unwrap(), home);
    assert_eq!(
        std::fs::read_to_string(home.join("AGENTS.md")).unwrap(),
        "My custom instructions."
    );
}

#[test]
fn collisions_and_path_characters_never_replace_other_folders() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("bots");
    let first = bot("../Sam / 🐙");
    let second = bot(&first.name);
    let home = ensure(&root, &first).unwrap();
    assert_eq!(
        home.parent(),
        Some(temp.path().join("bot-workspaces").as_path())
    );
    let other = ensure(&root, &second).unwrap();
    assert_ne!(home, other);
    assert!(other
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .ends_with(&second.id));
    let third = bot("Occupied");
    let occupied = temp.path().join("bot-workspaces/Occupied");
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("keep"), "user content").unwrap();
    let third_home = ensure(&root, &third).unwrap();
    assert_ne!(third_home, occupied);
    assert_eq!(
        std::fs::read_to_string(occupied.join("keep")).unwrap(),
        "user content"
    );
    assert!(ensure(
        &root,
        &Bot {
            id: "../escape".into(),
            ..third
        },
    )
    .is_err());
}

#[test]
fn codex_rejects_changed_links_and_leaves_ordinary_project_paths_alone() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("bots");
    let main = bot("Chief");
    let home = ensure(&root, &main).unwrap();
    let teammate = bot("Sam");
    let other = ensure(&root, &teammate).unwrap();
    let project = temp.path().join("old project");
    symlink(&other, &project).unwrap();
    assert_eq!(codex_cwd(&root, &main.id, &project).unwrap(), project);
    assert!(codex_cwd(&root, &teammate.id, &home).is_err());
    assert!(codex_cwd(&root, "../project", &home).is_err());
    std::fs::remove_file(&home).unwrap();
    assert!(codex_cwd(&root, &main.id, &home).is_err());
    symlink(&other, &home).unwrap();
    assert!(codex_cwd(&root, &main.id, &home).is_err());
}

#[test]
fn codex_does_not_follow_a_replaced_owner_directory() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("bots");
    let main = bot("Chief");
    let home = ensure(&root, &main).unwrap();
    let owner = root.join(&main.id);
    let original = root.join("moved");
    std::fs::rename(&owner, &original).unwrap();
    std::os::unix::fs::symlink(&original, &owner).unwrap();
    assert_eq!(
        home.canonicalize().unwrap(),
        original.canonicalize().unwrap()
    );
    assert!(codex_cwd(&root, &main.id, &home).is_err());
}

#[test]
fn session_pointer_cannot_be_overwritten_by_a_retired_session() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("bots");
    let mut bot = bot("Sam's Bot");
    bot.projects = vec!["/project".into()];
    let home = ensure(&root, &bot).unwrap();
    let store = Store::test(&temp.path().join("native.sqlite")).unwrap();
    let mut first = store.create("codex", home.to_str().unwrap()).unwrap();
    write_session(&root, &bot, &first).unwrap();
    let path = home.join("SESSION.md");
    assert!(std::fs::read_to_string(&path)
        .unwrap()
        .contains("Send the Bot a message"));
    first.provider_id = Some("saved-thread".into());
    refresh_session(&root, &bot, &first).unwrap();
    let pointer = std::fs::read_to_string(&path).unwrap();
    assert!(pointer.contains("codex resume --cd"));
    let command = pointer
        .lines()
        .find(|line| line.starts_with("codex "))
        .unwrap();
    let args = shlex::split(command).unwrap();
    let owner = root.join(&bot.id).canonicalize().unwrap();
    let cd = pointer
        .lines()
        .find(|line| line.starts_with("cd "))
        .unwrap();
    assert_eq!(shlex::split(cd).unwrap(), ["cd", owner.to_str().unwrap()]);
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--cd", owner.to_str().unwrap()]));
    assert!(pointer.contains(&format!("Working directory: {}", home.display())));
    assert!(args
        .windows(2)
        .any(|pair| pair == ["--add-dir", "/project"]));
    assert_eq!(&args[args.len() - 2..], &["--", "saved-thread"]);
    assert!(pointer.contains("- /project"));

    let second = store.create("codex", home.to_str().unwrap()).unwrap();
    write_session(&root, &bot, &second).unwrap();
    let new_pointer = std::fs::read_to_string(&path).unwrap();
    refresh_session(&root, &bot, &first).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), new_pointer);
    std::fs::write(&path, "My own session notes.").unwrap();
    write_session(&root, &bot, &second).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "My own session notes."
    );
}
