# Verification

Use the pinned Rust toolchain, Node.js 24 or newer, and `cargo-nextest`. Run the commands from the repository root.

```sh
npm run check
```

This runs tooling tests, Rust formatting, Clippy, and the Rust suite with a separate process for each test. Use `npm run check:fast` for the same tooling and lint checks with just the core Rust tests. After changing embedded viewer assets, run `npm run assets` and check the generated files. The asset build verifies fallback highlighting, folding, and Find.

Tooling checks cover the packaging scripts, dependency boundaries, and documentation names, links, and plain-English companions. `Store::test` opens a disposable database with the current schema. A caller-owned temporary path supports close and reopen checks. Local CLI stand-ins exercise acceptance, rejection, Stop, and receipt recovery.

## Desktop checks

Use a fresh directory for `VORKSPACE_DEV_DATA_DIR`, then launch `npm run dev -- --dev-data --chat-fixture`. Check the composer, file links to source locations, Find and Copy, and refresh after modifying a disposable file externally. Include a local HTML page that uses a nearby stylesheet and script.

With a signed-in provider, send a prompt and quit during the reply. Type **r** then Enter in the shell running npm to reopen with the same test database. Check that the conversation can reconnect to active work or display the finished reply. Use Stop to cancel an active request and verify the draft you typed afterward survives. Provider sign-in and CLI histories use their own locations. See the [provider guide](providers.md).

## Check Find, Home and Analytics

In both a new Bot chat and an empty session, type a draft, press **⌘F**, enter a query and press **Escape**. Check the draft and caret. Repeat with a match in folded command output, then use **⌘G** to reach the next match. Leave Find open on a running session, switch panes, return and press **Escape**. Find should close while the session keeps running. Check the native menu and shortcuts in a window.

On [Home](home.md), add a timed item and ask Chief to add a second one. Check that neither starts work. With an unsent draft in a Bot chat, choose **Send to Bot** for one item. Check that only the selected item and its deadline arrive and the draft remains.

Compare **API cost** on Home with **Analytics → Usage** over the same period and all providers. Reopen a saved Codex chat and check that restoring context leaves usage unchanged. Repeat after another reply and verify only new usage was added. Keep the selected rates constant during the comparison.

## Check a delegated build

Launch with an empty development data directory and a disposable working folder. Go through [setup](setup.md), quit partway and check that it reopens on the same screen. Finish it and check that only Chief appears and no provider starts until you send a message. Ask an ordinary question, then request a build with testable acceptance criteria. Use **Tasks** to inspect ownership and **Sessions** to follow execution. Check the ticket log after completion and reopen the app to verify the records remain linked.

The desktop test `tickets_route_work_to_separate_sessions_and_log_both_reports` runs a local CLI stand-in through the runner, app controls and UI. It sets a two-session team limit and a one-session limit per Bot, keeps a second owner’s session queued, sends another user message to Chief and checks the final log and session identities. Core work tests cover rejected starts, retries, reassignment, dependencies and queue recovery. The Home and conversation tests exercise exact request ownership, drafts, switching between requests and stale approval rejection.

## Check chats on another Mac

Copy the same `vorkspace-desktop` build to the other Mac, then run `vorkspace-desktop --remote HOST --remote-app PATH --check-data`. It prints the time to connect and to open each of the 20 most recent chats. Add `--remote-db PATH` to use a disposable database there. Run it without `--check-data` to open the window, put the other Mac to sleep and wake it, and check that the chat stays on screen and the window reconnects.

## Render and performance checks

List ignored tests with `cargo nextest list --locked --cargo-profile verify --workspace --run-ignored ignored-only`. On a Metal-capable Mac, exercise the renderer with `cargo nextest run --locked --cargo-profile verify -p vorkspace-desktop --run-ignored ignored-only -E 'test(metal_tests::)'`. The `ui_parity_capture` test writes dark-theme desktop captures to an existing absolute directory configured through `VORKSPACE_UI_PARITY_DIR`. The `setup_capture` test draws both setup screens in each state, and Chief’s empty chat, to the same directory. Keep captures outside the repository. Live notices can appear in a capture.

The README’s pictures come from `readme_capture`, which draws the real window over made-up work. Set `VORKSPACE_README_CAPTURE_DIR` to an existing absolute folder, run that ignored test, then add the Mac window frame with `swift scripts/assets/frame-window.swift team.png tasks.png`. Save the results in `docs/assets/`.

`npm run benchmark:native` measures the offscreen shell in the `perf` profile against 300 synthetic sessions and a 4,000-row history. `scene_*` measures main-thread CPU frame work for redraw, composer input, and appending to settled history. `metal_render_readback` also includes Metal rendering and pixel readback. Results are medians over fresh processes. Save or compare a run with `-- --save <path>` and `-- --compare <path>`.

`npm run load:native` streams six conversations through a separate turn runner, using local stand-ins for the provider CLI and disposable data. Halfway through, the app process exits without cleanup. A second process reattaches to the live turns and finishes. The test fails if any streamed text is lost, repeated or reordered, if the window disagrees with storage, or if the runner or a provider process stays behind. It prints memory, CPU, disk writes, tab switches and per-tick work for you to compare. It does not enforce limits on them. The app side runs offscreen and performs thread pool work inline, so its timings overstate the main thread. `VORKSPACE_LOAD_SECONDS` sets the length, 60 by default. `VORKSPACE_LOAD_PACE` speeds up the providers to build long conversations sooner. `VORKSPACE_LOAD_TOOL_KIB` sets how much each tool prints, 64 by default. Use 2 to see the fixed cost of saving.

Set `VORKSPACE_LOAD_HOME=1` with `npm run load:native` to alternate between Home and chat tabs. The first process exits on Home with all six tabs still open. The second verifies that reconnecting restores the tabs and leaves Home selected. Home switch timings include work performed by the offscreen test executor.

Set `VORKSPACE_LOAD_HOME=decisions` to hold one question and one command approval open on separate provider processes while the four other chats continue. The two requests reuse the same provider request number. The first app checks both rows on Home and exits without answering. The second reconnects and opens each row and uses the controls in its source conversation to select a specific option and deny the command. The stand-ins check the wire replies, and the coordinator checks that each came back to its original process.

The `verify` profile keeps QuickJS optimized so file analysis, diagrams, and visual tests use representative interpreter timings.

## Bundles and updates

Use `VORKSPACE_NO_INSTALL=1 npm run build` to put the bundle in the output directory only. Native CI separately packages the `verify` executable and checks the bundle’s signature. See [updates](updates.md) for release packaging. Use disposable apps and data to check signature rejection, installation, relaunch, and reopening drafts and settings. Verify that an unsupported format is refused. Keep test feeds and signing keys outside the repository.

The release-helper tests run under `npm run test:tooling`. Set `VORKSPACE_TEST_SPARKLE` to the pinned Sparkle distribution directory to include the signed archive tests, which generate temporary keys and app bundles.
