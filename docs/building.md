# Building Vorkspace

The root Cargo workspace builds the desktop app and its shared crates. See the [repository map](repository.md) for their responsibilities.

## Requirements

- macOS 26 or newer, with Xcode, the macOS 26 or newer SDK, and the Metal Toolchain.
- Rust through `rustup`. The checkout pins the compiler, Rustfmt, Clippy, and LLVM tools in `rust-toolchain.toml`.
- Node.js 24 or newer and Python 3 for the build and packaging scripts.
- [cargo-nextest](https://nexte.st) for the Rust checks. Install it with `cargo install --locked cargo-nextest`.

Check the Metal compiler with `xcrun --sdk macosx metal --version`. If it is missing, run `xcodebuild -downloadComponent MetalToolchain` and then `xcrun --kill-cache`.

## Development

```sh
npm run dev -- --cwd /path/to/folder
```

The development runner builds with the `native-dev` Cargo profile and opens `target/native-dev/vorkspace.app` using your normal desktop data. Type **r** then Enter in the shell running npm to rebuild and reopen the app. The runner reports when it launches the app, and the app reports when its first frame is drawn. A failed build leaves the current app running. Ctrl+C stops the development runner and requests normal app shutdown.

| Option | Effect |
| --- | --- |
| `--release` | Build with the release profile. Normal desktop launches install in Applications when permitted. Isolated launches and read-only checks use the bundle in the output directory. |
| `--profile NAME` | Select a Cargo profile. Use `native-dev` for day-to-day development. |
| `--dev-data` | Use isolated development data. Set `VORKSPACE_DEV_DATA_DIR` to choose its directory. |
| `--vorkspace-data` | Use the default desktop database. |
| `--vorkspace-db PATH` | Select an explicit database. See [data selection](data-storage.md). |
| `--cwd PATH` | Use this folder at startup. An explicit path can initialize the first shared folder in a fresh workspace. Manage existing access under **Settings → Filesystem**. |
| `--check-data` | Validate and list the selected database read-only, then exit. |
| `--fixture`, `--chat-fixture`, `--visual-fixture` | Seed sample conversations in `--dev-data` mode. |

## Local and published builds

```sh
VORKSPACE_NO_INSTALL=1 npm run build
```

This creates `target/release/vorkspace.app`. Run `npm run build` to also install the bundle at `/Applications/vorkspace.app` when permitted. The installer stages the full bundle before publishing it. `CARGO_BUILD_TARGET` adds a target-triple directory, and `CARGO_BUILD_JOBS` controls concurrency. The build command packages the app. Launch it from Finder when it is ready.

Choose **Restart vorkspace** in the app menu or Command Palette to relaunch the same bundle after rebuilding. The default shortcut is ⌘⌥R. Restart runs the normal shutdown hooks and waits for the old app process to exit. Use the development runner’s **r** command to build and reopen in one step.

Packaging verifies that each executable slice targets macOS 26.0 before signing, then verifies the signature. `native-dev` bundles skip both checks. It stages the executable and icon with copy-on-write clones where supported. Signing can still allocate a separate executable. The manually triggered **Mac release** workflow selects the version and prepares release notes, runs checks, builds the app, and verifies its signed update files and disk image before publishing. See [signed update packaging](updates.md) for release configuration.

## Generated assets and checks

`npm run assets` uses pinned dependencies from `embedded/editor` to regenerate the fallback language and Find bundles in `crates/vorkspace-editor/assets/`. Cargo embeds the committed files. Use this command after changing their sources. The root npm check scripts use Node’s built-ins.

`npm run check` runs tooling, formatting, Clippy, and the workspace tests. `npm run check:fast` uses the same tooling and lint checks with just the core Rust tests. The `verify` profile keeps debug assertions and optimizes shared dependencies, including QuickJS. Native CI regenerates assets, runs the checks, and verifies packaging and signing with the `verify` build. See [verification](testing.md).

## Build output

Use the checkout’s shared Cargo output. `native-dev` uses incremental compilation and disables local link-time optimization. It leaves the desktop and view crates unoptimized because they are recompiled most often, and optimizes VorkUI and the other shared crates. An edit to the view crate also recompiles the desktop crate that uses it. `verify` disables incremental compilation. `npm run dev`, `npm run test:rust`, and `npm run check:fast` prune older binaries and incremental caches after successful work. After running Cargo directly, run `npm run target:prune`.

If you use a new linked worktree, run `npm run worktree:seed` before its first build. It copies existing Cargo output from the main checkout using APFS copy-on-write. Native CI and Mac release cache compatible compiled dependencies and still rebuild application source and run the checks.
