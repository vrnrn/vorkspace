# Repository map

One executable serves both the desktop and the on-demand turn runner. A new Send starts the same executable with the internal `--vorkspace-runner` flag if needed. The runner owns the provider CLI processes for Codex, Claude Code, and omp. The desktop can reconnect to running work when it reopens.

| Path | Responsibility |
| --- | --- |
| `crates/vorkspace-desktop/` | App startup, window shell, conversations, Bots, file views, and settings |
| `crates/vorkspace-view/` | Transcript, Markdown, code, diagrams, visuals, text input, menus, controls, and icons |
| `crates/vorkspace-core/` | Provider protocols, database, shared folder lookup, Bot state, and app action validation |
| `crates/vorkspace-runtime/` | Turn runner, provider event processing, submission receipts, and durable output |
| `crates/vorkspace-ui/` | Shared preferences, dark theme, layout components, and animation clock |
| `crates/vorkspace-editor/` | File viewer syntax highlighting, folding, and Find |
| `crates/vorkspace-model/` | Shared pane layout and Markdown models |
| `crates/vorkspace-macos/` | AppKit integration, filesystem events, updater, restart, and stall diagnostics |
| `crates/vorkui/` | Native windowing, input, layout, text, accessibility, and Metal rendering |
| `embedded/editor/` | Fallback language grammars and Find bundles for QuickJS |
| `crates/vorkspace-desktop/fixtures/` | Visual examples for isolated development |
| `scripts/desktop/` | Build, package, sign, and run development bundles |
| `scripts/release/` | Version preparation and signed update packaging |
| `scripts/checks/`, `scripts/benchmarks/`, `scripts/assets/` | Tooling checks, synthetic benchmarks, and icon generation |
| `pricing/models.json` | [Standard API prices](home.md#analytics) included in the app and checked for updates on GitHub |
| `licenses/` | Third-party notices |
| `docs/`, `docs/eli5/` | Technical guides and plain-English companions |

## Startup, turns, and views

In the desktop, `launch.rs` selects the data source and loads saved state before opening the window. `workspace.rs` and `workspace/` own tab identities and split trees. The `shell` modules route navigation and layout changes. `session_directory.rs` owns the ordered session index. `SessionHistory` in `session_loading.rs` limits inactive histories to four chats and 16 MiB of estimated memory. `conversation/` and `composer/` connect chat and input to the runtime. In the view crate, `transcript/history.rs` loads recent turns and expands older history on demand. That crate knows nothing about the Shell, conversations or Bots, so editing them leaves it compiled. `file_tools/` owns Explorer, Quick Open, and the [read-only file viewer](file-viewer.md).

The desktop’s `shell/home/` and `shell/analytics/` draw Home and Analytics. In the core, `store/action_items.rs` handles checklist changes and `store/bot_main.rs` checks requests from Chief. For costs, follow the provider counts in `agent/usage.rs` to saved turns, then `store/usage.rs` and `analytics/` for calendar totals, task attribution and pricing. The composer’s context indicator shows the latest context reading, which can fall when a provider summarizes a conversation.

The task board and session browser live under `crates/vorkspace-desktop/src/shell/board`. In the core, `work.rs` defines the work records, `store/work.rs` applies edits and `store/work/sessions.rs` connects ticket activity to the execution queue. The desktop’s `bots/tasks.rs` dispatches those sessions and returns their results.

In the core, `database.rs` validates and opens SQLite, `store/` owns persisted conversations and Bot state, and `provider/` handles provider transports. `shell_env.rs` controls the environment passed to child processes. `bot/bridge.rs` and `bot/api.rs` authenticate and validate app actions. The desktop checks shared folder access and the active turn before applying an action.

In the runtime, `runtime/runner/` connects the app to the separate runner, `runtime/running_turn/` applies provider events, and `runtime/submissions.rs` ties a send to its exact input revision. The runner can complete and save a reply after the window closes. The core’s `bot/habits.rs` validates and edits schedules. The top-level `schedule.rs` coordinates the Bot rules and the store to reconcile saved outcomes and claim due work. The desktop’s `bots/scheduler.rs` owns the timer, active views and approval deadlines while the app is open.

## Generated files and tests

Run `npm run assets` after changing `embedded/editor/`. Cargo reads the committed bundles from `crates/vorkspace-editor/assets/`. The root `build/` and `target/` directories hold disposable output.

Rust tests live beside the modules they exercise. Helpers shared across crates use the `test-support` feature. Tool tests sit beside scripts or under `scripts/checks/`. See [verification](testing.md) for the checks and hardware requirements.
