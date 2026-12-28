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

## Check a delegated build

Launch with an empty development data directory and a disposable working folder. Check that only Chief appears and no provider starts until you send a message. Ask an ordinary question, then request a build with testable acceptance criteria. Use **Tasks** to inspect ownership and **Sessions** to follow execution. Check the ticket log after completion and reopen the app to verify the records remain linked.

The desktop test `tickets_route_work_to_separate_sessions_and_log_both_reports` runs a local CLI stand-in through the runner, app controls and UI. It sets a two-session team limit and a one-session limit per Bot, keeps a second owner’s session queued, sends another user message to Chief and checks the final log and session identities. Core work tests cover rejected starts, retries, reassignment, dependencies and queue recovery. The Home and conversation tests exercise exact request ownership, drafts, switching between requests and stale approval rejection.

## Render and performance checks

List ignored tests with `cargo nextest list --locked --cargo-profile verify --workspace --run-ignored ignored-only`. On a Metal-capable Mac, exercise the renderer with `cargo nextest run --locked --cargo-profile verify -p vorkspace-desktop --run-ignored ignored-only -E 'test(metal_tests::)'`. The `ui_parity_capture` test writes dark-theme desktop captures to an existing absolute directory configured through `VORKSPACE_UI_PARITY_DIR`. Keep captures outside the repository. Live notices can appear in a capture.

`npm run benchmark:native` measures the offscreen shell in the `perf` profile against 300 synthetic sessions and a 4,000-row history. `scene_*` measures main-thread CPU frame work for redraw, composer input, and appending to settled history. `metal_render_readback` also includes Metal rendering and pixel readback. Results are medians over fresh processes. Save or compare a run with `-- --save <path>` and `-- --compare <path>`.

`npm run load:native` streams six conversations through a separate turn runner, using local stand-ins for the provider CLI and disposable data. Halfway through, the app process exits without cleanup. A second process reattaches to the live turns and finishes. The test fails if any streamed text is lost, repeated or reordered, if the window disagrees with storage, or if the runner or a provider process stays behind. It prints memory, CPU, disk writes, tab switches and per-tick work for you to compare. It does not enforce limits on them. The app side runs offscreen and performs thread pool work inline, so its timings overstate the main thread. `VORKSPACE_LOAD_SECONDS` sets the length, 60 by default. `VORKSPACE_LOAD_PACE` speeds up the providers to build long conversations sooner. `VORKSPACE_LOAD_TOOL_KIB` sets how much each tool prints, 64 by default. Use 2 to see the fixed cost of saving.

Set `VORKSPACE_LOAD_HOME=1` with `npm run load:native` to alternate between Home and chat tabs. The first process exits on Home with all six tabs still open. The second verifies that reconnecting restores the tabs and leaves Home selected. Home switch timings include work performed by the offscreen test executor.

Set `VORKSPACE_LOAD_HOME=decisions` to hold one question and one command approval open on separate provider processes while the four other chats continue. The two requests reuse the same provider request number. The first app checks both rows on Home and exits without answering. The second reconnects and opens each row and uses the controls in its source conversation to select a specific option and deny the command. The stand-ins check the wire replies, and the coordinator checks that each came back to its original process.

The `verify` profile keeps QuickJS optimized so file analysis, diagrams, and visual tests use representative interpreter timings.

## Offline provider reuse experiment

On macOS, the ignored core test `provider::runner::reuse_experiment::provider_reuse_measurements` compares fresh processes with a test-only bounded pool of retained Codex protocol transports. Build the core test executable with `cargo test --locked --profile verify -p vorkspace-core --lib --no-run`, then run that executable with `--exact provider::runner::reuse_experiment::provider_reuse_measurements --ignored --nocapture` in an isolated environment.

Set `VORKSPACE_PROVIDER_REUSE_FIXTURE` to a compatible inert protocol fixture executable and `VORKSPACE_PROVIDER_REUSE_OUTPUT` to an absolute JSON output path outside the repository. Give the test an empty temporary `HOME` whose path contains `vorkspace-provider-reuse-` and a temporary `TMPDIR`. The fixture is supplied separately and must implement the harness’s synthetic protocol, trace and failure cases. Never point this test at a signed-in provider CLI. It sends fixture prompts and is not a sandbox for an arbitrary executable.

The experiment compares one, four and eight conversations, first text and completion latency, admission delay, child count, retained RSS and cleanup. It checks Stop, expiry, configuration changes, idle death, late output and a lost acknowledgement after an effect. Its four-process cap, accelerated expiry and injected delays are experiment parameters. Synthetic output timing does not measure model response time. A real CLI’s version or initialization response also does not establish first-token latency. Production turns continue to start fresh provider processes.

## Bundles and updates

Use `VORKSPACE_NO_INSTALL=1 npm run build` to put the bundle in the output directory only. Native CI separately packages the `verify` executable and checks the bundle’s signature. See [updates](updates.md) for release packaging. Use disposable apps and data to check signature rejection, installation, relaunch, and reopening current-format drafts and settings. Verify that an unsupported format is refused. Keep test feeds and signing keys outside the repository.

The release-helper tests run under `npm run test:tooling`. Set `VORKSPACE_TEST_SPARKLE` to the pinned Sparkle distribution directory to include the signed archive tests, which generate temporary keys and app bundles.
