# Installing vorkspace

Existing users update with their usual update button once a release is published. Their saved data stays in place.

To build your own copy, run `npm run build`. On macOS, this packages the release build and updates `/Applications/vorkspace.app` directly.

The app opens your saved desktop data by default, keeping your sessions and projects persistent. If you ever need a separate sandbox database, pass `--dev-data`. [Data storage](data-storage.md) explains those locations.

Pick a [project](projects.md) at the top of the sidebar to see its files and changes. Your Bots and sessions stay together on the left. Drag the sidebar’s right edge to resize it. Click a Bot’s face to find its documents and recent work. Change colors, transparency and text size in **Settings → Appearance**.

Building does not publish the app. [Updates](updates.md) explains how to include the open-source updater and prepare signed downloads; paid Apple services are optional.
