# Finding your way around the repository

`crates/vorkspace-gpui` draws the desktop and handles clicks and typing. `crates/vorkspace-core` manages agents, Bots, saved work and files. The other crates handle specific jobs such as running sessions, drawing controls, understanding source code and working with macOS. They ship together as one desktop app.

`crates/vorkspace-terminal` interprets terminal output using Ghostty's library. Its included source and build dependencies live in `vendor/libghostty-vt`; the packaged app needs no separate Ghostty installation.

`vendor` holds our own copy of GPUI, the toolkit that draws the app. We change it directly and no longer follow the original project. It also holds a small repaired copy of `block`, a library GPUI's Mac code relies on.

Code only depends on code below it, so a change low down cannot quietly depend on something built on top of it. A test checks this rule.

The session runtime can save Bot card updates without a window. The app starts the saver when needed and gives accepted updates time to finish when you quit.

A finished turn tells the composer whether it completed, stopped, or failed. Changing a session preference can save the setting without reading or rewriting old turn receipts.

`embedded/editor` contains JavaScript tools for editing and formatting code. `scripts` contains developer tools for building, testing, measuring, and packaging the app. `crates/vorkspace-gpui/fixtures` contains example visuals, while `vendor` and `licenses` keep dependency code and its legal notices.

The main window remembers your projects, tabs and splits. One background writer saves the latest layout. The app checks that important changes such as archiving a project reached disk before showing the result. Notes handles saving separately from the list and editor.

Renaming a chat or editing a draft updates its entry in the list. The app checks project files when an action can change them, such as a reply finishing or a chat moving to another worktree. The chat can update a status label while keeping the messages already on screen.

The title bar and Changes panel use the same check for changes in a folder. Each checkout keeps its own results.

The launch code picks the data folder and reads saved state before the first window opens. Quit and restart use the same shutdown code and give pending Bot saves and reminder changes time to finish.

Tests sit near the code they check. `docs` explains the app, and `docs/eli5` explains the same topics in simpler language. Temporary build output, personal data, and work logs are kept separate from the maintained source.
