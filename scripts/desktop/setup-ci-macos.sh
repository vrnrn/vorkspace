#!/usr/bin/env bash
# Use the same pinned Rust components in CI and releases.
set -euo pipefail
cd "$(dirname "$0")/../.."
test "$(uname -s)" = Darwin
: "${RUNNER_TEMP:?This setup is for a GitHub Actions runner}"
: "${GITHUB_PATH:?Missing GitHub Actions path file}"
: "${GITHUB_ENV:?Missing GitHub Actions environment file}"

# rustup installs the toolchain and components declared in rust-toolchain.toml.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
printf '%s\n' "${CARGO_HOME:-$HOME/.cargo}/bin" >> "$GITHUB_PATH"
rustup toolchain install --no-self-update
compiler_bin=$(dirname "$(rustup which cargo)")
export PATH="$compiler_bin:$PATH"
printf '%s\n' "$compiler_bin" >> "$GITHUB_PATH"
rustc --version --verbose
sdk=$(xcrun --sdk macosx --show-sdk-version)
if ! xcrun --sdk macosx metal --version >/dev/null 2>&1; then
  xcodebuild -downloadComponent MetalToolchain
  xcrun --kill-cache
  xcrun --sdk macosx metal --version
fi
test "${sdk%%.*}" -ge 26
printf 'VORKSPACE_BUILD_SDK=%s\n' "$sdk" >> "$GITHUB_ENV"
