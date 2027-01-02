//! A ticket spans shared folders. Resolve its references on demand, without
//! guessing a working directory from the frontmost chat or scanning in paint.
use super::*;
use crate::file_tools::file_pane::FileTab;
use std::path::{Component, Path};
use vorkspace_core::files;

struct Artifact {
    tab: FileTab,
    location: Option<(usize, usize)>,
    finder: bool,
}

fn local(reference: &str) -> bool {
    !reference.trim().is_empty()
        && (!reference.contains("://") || reference.starts_with("file:///"))
        && !reference.starts_with("//")
        && !reference.contains(['\n', '\r', '\0'])
        && !Path::new(reference)
            .components()
            .any(|c| c == Component::ParentDir)
        && (reference.contains('/')
            || Path::new(reference).extension().is_some()
            || !reference.contains(':'))
}

fn show_in_finder(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("app"))
        || files::document::opens_externally(path)
}

fn locate(reference: &str, roots: &[String]) -> Result<Artifact, String> {
    if !local(reference) {
        return Err("This reference is not a local file.".into());
    }
    let mut found: Option<Artifact> = None;
    for root in roots {
        let (candidate, location) = crate::file_link::resolve(reference, root, &[], |_| false);
        let candidate = Path::new(&candidate);
        if !candidate.starts_with(root) {
            continue;
        }
        let Ok(path) = candidate.canonicalize() else {
            continue;
        };
        // A file or its parent may have been replaced by an outbound symlink.
        if !path.starts_with(root) {
            continue;
        }
        let Ok(info) = path.metadata() else { continue };
        if !info.is_dir() && !info.is_file() {
            continue;
        }
        let Some(name) = path.to_str() else { continue };
        if let Some(previous) = &found {
            if previous.tab.path != name {
                return Err("More than one shared folder contains this file. Use its full path in a task note.".into());
            }
            continue;
        }
        found = Some(Artifact {
            tab: FileTab {
                cwd: root.clone(),
                path: name.to_owned(),
            },
            location,
            finder: info.is_dir() || show_in_finder(&path),
        });
    }
    found.ok_or_else(|| "Couldn’t find this file in your shared folders. Check its path and Settings → Filesystem.".into())
}

impl Shell {
    pub(super) fn work_artifacts(&self, items: &[String], cx: &Context<Self>) -> Div {
        section("Artifacts").children(items.iter().enumerate().map(|(i, text)| {
            let text = SharedString::from(text.clone());
            let label = div()
                .flex_1()
                .min_w_0()
                .text_size(px(14.))
                .line_height(px(21.))
                .text_color(content(0.8))
                .child(text.clone());
            let primary = if local(&text) {
                let reference = text.clone();
                let finder = text.ends_with('/') || show_in_finder(text.as_ref());
                let action = if finder { "Show in Finder" } else { "View" };
                button(("work-open-artifact", i), format!("{action} {text}"), true)
                    .debug_selector(move || format!("work-open-artifact-{i}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded(px(radius::CONTROL))
                    .cursor_pointer()
                    .hover(|s| s.bg(fluid::hover(0.06)))
                    .child(icon(if finder { "folder" } else { "file" }, 15.))
                    .child(label)
                    .when(finder, |d| d.child(quiet("Show in Finder")))
                    .child(
                        icon(
                            if finder {
                                "external-link"
                            } else {
                                "chevron-right"
                            },
                            12.,
                        )
                        .text_color(content(0.5)),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.follow_artifact(reference.clone(), cx);
                    }))
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon("file", 15.))
                    .child(label)
            };
            row().child(primary.flex_1().min_w_0().py_1()).child(
                crate::controls::icon_button(
                    ("work-copy-artifact", i),
                    "Copy artifact reference",
                    true,
                )
                .child(icon("copy", 14.))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()))
                }),
            )
        }))
    }

    fn follow_artifact(&mut self, reference: SharedString, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let revision = self.navigation_revision;
        let lookup = cx.background_executor().spawn(async move {
            let roots = locked(&store)?.filesystem_roots()?;
            let file = locate(&reference, &roots)?;
            if !locked(&store)?.filesystem_roots()?.contains(&file.tab.cwd) {
                return Err("This folder is no longer shared.".into());
            }
            Ok::<_, String>(file)
        });
        // Leaving the ticket cancels this jump, including a slow volume lookup.
        self.pages.board.jump = Some(cx.spawn(async move |this, cx| {
            let file = lookup.await;
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.pages.board.jump = None;
                if !shell.pages.board.visible
                    || shell.pages.board.edit.is_some()
                    || shell.pages.settings.is_some()
                    || shell.navigation_revision != revision
                {
                    return;
                }
                let file = match file {
                    Err(message) => return shell.artifact_error(message, cx),
                    Ok(file) if !shell.workspace.shared_folder(&file.tab.path) => {
                        return shell.artifact_error("This folder is no longer shared.".into(), cx);
                    }
                    Ok(file) => file,
                };
                // A build artifact may be an executable bundle. Never launch it.
                if file.finder {
                    let reveal = cx
                        .background_executor()
                        .spawn(async move { files::reveal_path(Path::new(&file.tab.path)) });
                    cx.spawn(async move |this, cx| {
                        if let Err(error) = reveal.await {
                            let _ = this.update(cx, |shell, cx| shell.artifact_error(error, cx));
                        }
                    })
                    .detach();
                } else if let Some(pane) = shell.open_file_tab(file.tab, true, window, cx)
                    && let Some((line, column)) = file.location
                {
                    pane.update(cx, |pane, cx| pane.navigate_file(line, column, cx));
                }
            });
        }));
    }

    fn artifact_error(&self, message: String, cx: &mut Context<Self>) {
        self.notification_state.file_error.update(cx, |notice, cx| {
            notice.set_message(Some(message), cx);
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_task_file_must_have_one_unambiguous_destination_in_a_shared_folder() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let roots = ["first", "second"].map(|name| {
            let root = folder.join(name);
            std::fs::create_dir(&root).unwrap();
            root.to_str().unwrap().to_owned()
        });
        let file = Path::new(&roots[1]).join("build report.log");
        std::fs::write(&file, "complete").unwrap();
        let target = locate("build%20report.log#L18", &roots).unwrap();
        assert_eq!(target.tab.cwd, roots[1]);
        assert_eq!(Path::new(&target.tab.path), file);
        assert_eq!(target.location, Some((18, 1)));
        assert!(!target.finder);
        std::fs::write(Path::new(&roots[0]).join("build report.log"), "failed").unwrap();
        assert!(locate("build report.log", &roots).is_err());
        assert!(locate(file.to_str().unwrap(), &roots).is_ok());
        for bad in [
            "https://example.com/log",
            "../second/build report.log",
            "file://host/file.log",
            "missing.log",
        ] {
            assert!(locate(bad, &roots).is_err());
        }
    }

    #[test]
    fn builds_are_revealed_and_outbound_links_are_refused() {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let root = parent.join("Shared");
        let roots = [root.to_string_lossy().into_owned()];
        std::fs::create_dir_all(root.join("dist/Widget.app")).unwrap();
        std::fs::create_dir(root.join("Build Output")).unwrap();
        std::fs::write(root.join("Release Notes"), "Details").unwrap();
        let notes = locate("Release Notes", &roots).unwrap();
        assert_eq!(Path::new(&notes.tab.path), root.join("Release Notes"));
        assert!(!notes.finder);
        std::fs::write(root.join("review.mov"), "").unwrap();
        for name in ["dist", "Build Output", "dist/Widget.app", "review.mov"] {
            assert!(locate(name, &roots).unwrap().finder);
        }
        let outside = parent.join("private.txt");
        std::fs::write(&outside, "not shared").unwrap();
        assert!(locate(outside.to_str().unwrap(), &roots).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&parent, root.join("link")).unwrap();
            assert!(locate("link/private.txt", &roots).is_err());
        }
    }
}
