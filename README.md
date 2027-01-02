<p align="center">
  <img src="docs/assets/vorkspace-banner.png" alt="vorkspace" width="760" />
</p>

# vorkspace

A native Mac workspace for coding agents, shared folders and conversations.

Vorkspace runs Claude Code, Codex, and omp through their local CLIs. Its interface uses VorkUI, a Rust library built with AppKit, Core Text, and Metal.

A fresh workspace starts with **Chief**. Tell Chief what you want. For work on disk, choose the [folders](docs/folders.md) the team can use under **Settings → Filesystem**. Chief can own a task or assign it to an existing teammate. Each task keeps its owner, acceptance criteria, linked sessions and work log. Epics group related tasks.

Answer questions, review actions and approve hires in the chat that asked. [Home](docs/home.md) or **⇧⌘H** shows who needs you. Select a name to open the exact conversation. Home also appears when you close the last tab. The starting team budget is five teammates plus Chief.

## Run locally

You need macOS 26 or newer, Xcode with the macOS 26 SDK and Metal Toolchain, Rust through `rustup`, Node.js 24 or newer, and Python 3. Install and sign in to at least one supported [provider CLI](docs/providers.md).

```sh
npm run dev -- --cwd /path/to/folder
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
- Persistent Bots with memory, scheduled habits, direct messages and reports.
- A task board, searchable sessions and configurable limits for concurrent work.
- [Personal action items](docs/home.md#personal-action-items) with optional deadlines. Ask Chief to add one or send one to a Bot yourself.
- [Analytics](docs/home.md#analytics) for token usage, estimated API cost, Bot requests and running work.
- Command and skill suggestions for Claude Code and Codex.
- Charts, 2D drawings, Mermaid, and SVG in chats and reports.
- Signed app updates checked at launch, plus release notes in Settings.

See the [documentation index](docs/README.md) for guides and plain-English companions, and the [repository map](docs/repository.md) for source ownership.

## License

Vorkspace and VorkUI are free to use, change and share, including at work. You may not sell them. The terms are the MIT License with the Commons Clause, so the source is public but this is not an OSI-approved open source license. See [LICENSE](LICENSE).

Code from other authors keeps its own license. See [NOTICE](NOTICE) for attribution and embedded dependency notices.
