# Building Vorkspace

Use macOS 26 or newer. Install Rust through `rustup`, Node.js 24 or newer, Python 3, and Xcode with the macOS SDK and Metal Toolchain. The checkout chooses the Rust version. Install `cargo-nextest` with `cargo install --locked cargo-nextest` to run Rust tests. See the [technical build guide](../building.md) if the Metal compiler is missing.

Run `npm run dev` to build the app and launch it from its build folder. Type **r** then Enter in the shell running npm to rebuild and reopen it. These builds favor a quick rebuild over top speed in the app. The shell shows how long the first frame took to appear. Add `--dev-data` to use practice data, and use `VORKSPACE_DEV_DATA_DIR` to choose its folder. The `--chat-fixture` flag adds a sample conversation in that mode. Use **Settings → Filesystem** to add folders for everyone in the app.

Run `npm run build` to make an optimized copy and install it in Applications when permitted. Run `VORKSPACE_NO_INSTALL=1 npm run build` to keep the copy in the build folder. **Restart vorkspace** reopens the same app bundle after a build.

Use `npm run check` to check build tools and Rust code. `npm run assets` regenerates the app’s packaged tools for highlighting code and finding text in files. Automated checks reuse compiled dependencies when possible and still run the tests. A published release goes through a separately started workflow that checks, signs, and packages it.

Build output takes disk space. Where the Mac supports it, packaging shares the original files’ disk space until signing changes them. Keep a single build folder per checkout. If you invoke Cargo directly, run `npm run target:prune` afterward. If you work in a newly linked checkout, `npm run worktree:seed` lets it reuse Cargo output from the main checkout.
