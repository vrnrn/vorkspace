<p align="center">
  <img src="docs/assets/vorkspace-banner.png" alt="vorkspace" width="760" />
</p>

# vorkspace

A native GPUI workspace for working with coding agents, projects, conversations, files, terminals, and Bots.

The desktop and Copilot gateway run in Rust. Vorkspace supervises provider CLIs as child processes. The editor uses embedded JavaScript for code analysis and formatting.

## Run locally

You need macOS 26 or newer, Rust installed through `rustup` (the repository pins its toolchain), Zig 0.17.x, Node.js 24 or newer, and Xcode with macOS 26 platform components. Install and sign in to at least one supported [provider CLI](docs/providers.md).

```sh
npm run dev -- --cwd /path/to/project
```

This builds the app in the fast-rebuilding `native-dev` profile, runs it from `target/native-dev/`, and leaves `/Applications` alone. It opens your normal desktop data, so add `--dev-data` for an isolated launch. Type `r` then Enter in the terminal to rebuild and restart.

To test, install `cargo-nextest` once, then run the full check:

```sh
cargo install --locked cargo-nextest
npm ci
npm run check
```

`npm run build` makes the release bundle at `target/release/vorkspace.app` and installs it to `/Applications/vorkspace.app`. See [building](docs/building.md) for every option.

## Features and architecture

- Native conversations, approvals, Stop, drafts, attachments, provider accounts, and saved session history.
- Files, editor syntax and formatting, Git changes, worktrees, search, and terminal docks.
- Persistent Bots, scheduled habits, time-based automations, Markdown notes, and agent-generated visuals.
- Quick Composer for starting a session from any app.
- macOS app packaging with optional Sparkle signing and update configuration.

vorkspace requires macOS 26 or newer.

See the [repository map](docs/repository.md) for source ownership and the [documentation index](docs/README.md) for all guides.

Read [building](docs/building.md), [architecture](docs/architecture.md), [data continuity](docs/data-storage.md), and [release packaging](docs/updates.md). Each technical document has a matching plain-English version under `docs/eli5/`.

## License

MIT for application code; vendored GPUI code is Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for attribution and embedded dependency notices.
