# Installing a native build

Build from source using [building](building.md). On macOS, `npm run build` creates `target/release/vorkspace.app` and installs it directly to `/Applications/vorkspace.app`. All builds use existing desktop data by default, keeping sessions and project continuity persistent across builds.

Published updates use the installed app's usual updater. Release preparation provides the existing desktop download format alongside native Sparkle updates. Both replace the normal app bundle and retain its saved data. See [updates](updates.md) for signing and feed configuration.

Local builds are ad-hoc signed by default. Sparkle is enabled by supplying its framework during release packaging. Developer ID signing and notarization are optional. Building alone never publishes a release.

Release launches use existing desktop data. Isolated development data is available only when explicitly requested via `--dev-data`. See [data continuity](data-storage.md) before choosing `--vorkspace-db` or overriding the development directory.

The main window has one tab strip and a rail for Bots and sessions across [projects](projects.md). Pick a project at the top of the sidebar for Explorer and Changes. Drag the right edge to resize it or press ⇧⌘B to toggle it. The project menu opens notification settings. Open a Bot’s settings to change its folders. The Bot’s floating island lists changes, launched sessions and documents. In a narrow pane, use the Bot face or top-right button to reveal it. Settings → Appearance controls theme, translucency and interface scale.
