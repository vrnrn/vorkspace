# Installing Vorkspace

Vorkspace requires macOS 26 or newer. On Apple Silicon, open the disk image from the published release and drag Vorkspace to Applications. Open the app from Finder.

To build from source, follow [building](building.md) and run `npm run build`. This places the bundle in `target/release/vorkspace.app` and installs it at `/Applications/vorkspace.app` when permitted. For a bundle in the output directory alone, use `VORKSPACE_NO_INSTALL=1 npm run build`. Published builds use [Sparkle](updates.md) for updates. Local builds are ad-hoc signed by default.

## First launch

The default database is `~/Library/Application Support/Vorkspace Local/format-10/vorkspace.db`. To practice with separate data, run `npm run dev -- --dev-data`. See [data selection](data-storage.md).

Install and sign in to a supported [provider CLI](providers.md) to send messages. Vorkspace supports Codex, Claude Code, and omp. **Settings → Providers** shows detected executables, default models and CLI updates.

The first launch opens a short [setup](setup.md) that checks your CLIs and takes you to Chief. You can skip it and start in [Home](home.md) with **Ask Chief**. Open **Settings → Filesystem** and [add a folder](folders.md) to share it with every Bot and session. Use Explorer or ⌘P to find files. The **Documents** tab beside a Bot’s chat shows its material. Use **Bot settings** for its specialty, preferences and Habits. See the [file viewer guide](file-viewer.md) for reading local files.
