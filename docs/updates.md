# Native macOS updates

Stable releases publish a signed Sparkle ZIP and appcast for macOS 26 and later. Sparkle verifies the update, replaces the application bundle, and relaunches it. See [data storage](data-storage.md) for database format support.

App update checks run once per launch in bundles configured with Sparkle and a release feed. A release published while the app is open is picked up on the next launch. Provider CLI updates have their own settings and manual check. See [CLI updates](providers.md#cli-updates).

The manual **Mac release** workflow uses `MACOS_SPARKLE_SIGNING_KEY` with the seed matching `scripts/release/sparkle-public-key.txt`. It reserves an unused version and numeric build number and verifies the archive and the macOS minimum in the appcast.

Release preparation writes version-matched notes to `build/release-notes.md`. The release build requires matching notes of at most 1 MiB and embeds the complete file. Local builds without bundled notes fetch the matching published release notes on demand in **Settings → General → What's new**.

The desktop records the last observed version in its settings. A version change produces a single update notice. First launch in a new data folder stays quiet.

## Building an update-enabled app

Use the pinned, checksum-checked [Sparkle distribution](https://github.com/sparkle-project/Sparkle/releases/tag/2.9.6) with these commands.

```sh
python3 scripts/release/prepare-native-updates.py
VORKSPACE_SPARKLE_FRAMEWORK="$PWD/target/sparkle/Sparkle.framework" npm run build
```

The bundle declares macOS 26.0 as its minimum. Update packaging checks that the generated Sparkle item declares the same minimum. Bundle assembly checks that embedded frameworks support the bundle's deployment target.

Providing the framework enables the stable HTTPS appcast and the public key in `scripts/release/sparkle-public-key.txt`. The app includes Sparkle’s adjacent `LICENSE`. Set `VORKSPACE_UPDATE_FEED` and `VORKSPACE_UPDATE_PUBLIC_KEY` to use a custom HTTPS feed and its key. `VORKSPACE_BUILD_NUMBER` optionally supplies a numeric build number. It defaults to the app version and must increase between updates. [Stable appcast](https://github.com/vrnrn/vorkspace/releases/latest/download/vorkspace-updates.xml)

Releases up to 1.1.11 are a different app that checks `appcast.xml` and `latest.json` on the latest release. Never publish those names, so that app is not replaced by this one. The two keep separate bundle identifiers and data folders.

The packaging helper supports ad-hoc application signing. For Apple distribution signing, set `VORKSPACE_SIGNING_IDENTITY` to a Developer ID Application identity. The packager signs nested executables inside out and verifies the bundle. macOS trust and privacy prompts still depend on the signing identity and distribution method.

## Preparing a Sparkle update

Keep private signing keys outside the repository, owned by the current user with owner-only permissions. The Sparkle key file contains the base64 Ed25519 seed accepted by Sparkle's tools.

```sh
python3 scripts/release/package-native-update.py \
  target/release/vorkspace.app /path/to/native-update-archives \
  --ed-key-file /protected/sparkle.key \
  --download-url-prefix https://github.com/vrnrn/vorkspace/releases/download/mac-v1.0.0/
```

This verifies the application signature, creates and verifies the signed ZIP and writes the appcast. If `--ed-key-file` is omitted, Sparkle uses its existing Keychain key.

With `--notary-profile YOUR_KEYCHAIN_PROFILE`, the packager requires Developer ID signing, submits the bundle to Apple, and staples and validates the ticket. Omitting that option avoids Apple’s service.

Keep prior native archives and the existing appcast in the output directory for later versions. Archive names are never overwritten. Publish the verified files to the configured release endpoints through the release workflow.

Exercise the hosted feed with disposable apps and data. Check signature rejection, replacement, and relaunch. For builds using the same storage format, check that drafts and settings reopen. A different format must fail safely.
