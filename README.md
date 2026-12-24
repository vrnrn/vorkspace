<p align="center">
  <img src="docs/assets/vorkspace-banner.png" alt="vorkspace" width="760" />
</p>

# vorkspace

A native Mac workspace for coding agents, projects, conversations, files, and Bots.

Vorkspace runs Claude Code, Codex, and omp through their local CLIs. Its interface uses VorkUI, a Rust library built with AppKit, Core Text, and Metal.

## Run locally

You need macOS 26 or newer, Xcode with the macOS 26 SDK and Metal Toolchain, Rust through `rustup`, Node.js 24 or newer, and Python 3. Install and sign in to at least one supported [provider CLI](docs/providers.md).

```sh
npm run dev -- --cwd /path/to/project
```

This builds and runs `target/native-dev/vorkspace.app` with your normal desktop data. Add `--dev-data` for an isolated launch. Type `r` then Enter in the shell running npm to rebuild and restart.

Install `cargo-nextest` once before running the full check.

```sh
cargo install --locked cargo-nextest
npm ci
npm run check
```

`npm run build` creates `target/release/vorkspace.app` and installs it at `/Applications/vorkspace.app` when permitted. See the [build guide](docs/building.md) for launch and packaging options.

## Features and architecture

- Conversations with a saved draft, attachments, image annotation, approvals, and Stop.
- Tabs, splits, Quick Open, file search, and a read-only file viewer with syntax highlighting and rendered Markdown and HTML. Video and `.scope` files open in the macOS default app.
- Bots with project folders, memory, scheduled habits, direct messages, and reports.
- Charts, 2D drawings, Mermaid, and SVG in chats and reports.
- Signed app updates checked at launch, plus release notes in Settings.

See the [documentation index](docs/README.md) for guides and plain-English companions, and the [repository map](docs/repository.md) for source ownership.

## License

Vorkspace and VorkUI use the MIT license. See [LICENSE](LICENSE) and [NOTICE](NOTICE) for attribution and embedded dependency notices.
