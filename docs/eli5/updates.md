# Native updates, in plain English

Published releases use Sparkle. It checks the system requirement and the publisher’s signature before installing a new app. Vorkspace requires macOS 26 or newer.

The published app checks for a new version once when it starts. If a version comes out while Vorkspace is open, it checks again the next time you start the app. Updates for the programs that run your agents have [their own controls](providers.md#cli-updates).

The release workflow signs each download and checks the macOS requirement. Use [separate test data](data-storage.md) to try development builds.

Published builds include their release notes. Local builds can fetch the matching published notes from **Settings → General → What's new**. Vorkspace remembers which version you last opened and shows an update notice once after a change.

See [release preparation](../updates.md).
