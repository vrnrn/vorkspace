# Finding your way around the repository

`crates/vorkspace-desktop` runs the window and handles clicks and typing. `crates/vorkspace-core` manages saved work, files, Bots, and the rules for talking to provider programs. `crates/vorkui` draws the Mac interface and routes clicks and keyboard events.

When you press **Send**, the app can start another copy of its own program to run the turn. The code for that copy lives in `crates/vorkspace-runtime`. It talks to the Codex, Claude Code, or omp command-line program and saves replies so you can return to them after reopening the app. The app checks that Bot requests to open or change something belong to the current turn and shared folders.

`crates/vorkspace-view` draws what you read and type into: chat messages, code, diagrams, menus and text boxes. It is separate so that changing the rest of the desktop does not rebuild it.

Look in the desktop’s `shell/home` and `shell/analytics` folders for the two dashboards. The core saves your checklist in `store/action_items.rs` and calculates usage and costs in `store/usage.rs` and `analytics`. To update the model rates, see [how the app reads the pricing file](../home.md#analytics).

The desktop’s `shell/board` folder shows tasks and sessions. The core keeps the tasks, work log and waiting list together in `store/work`.

The desktop’s `file_tools` folder contains Explorer, Quick Open, and the read-only viewer. The `vorkspace-editor` crate and `embedded/editor` provide code highlighting, folding, and Find. The desktop’s `bots` folder contains Bot settings and the timer that runs while the app is open. The core keeps the rules for each Habit separate from the code that checks saved results and starts due work. When you switch between chats, the desktop keeps a small list of recent conversations ready and loads older messages when you need them.

The desktop’s `remote_window.rs` shows chats saved on another Mac. The code that connects the two Macs is in the runtime’s `runner` folder.

`site` holds the website: the main page, a branding page and the help pages. Run `npm run site` to see it on your own Mac. Once a change reaches the `main` branch, Cloudflare builds the website again and puts it online.

`scripts` contains developer tools for building, testing, measuring, and packaging. Tests sit near the code they check. `docs` explains the app, and `docs/eli5` covers the same topics in simpler language.
