# File viewer

Explorer starts closed each time you open Vorkspace. Click the folder icon at the top of the window or press ⇧⌘B to show or hide it.

Add a folder under **Settings → Filesystem** to share it with your team. Pick a file in Explorer, press ⌘P to find it by name, or follow a link in a Bot conversation. The file opens in a tab or split. A link to a line opens the source at that location. You can read highlighted code, find text with ⌘F, and copy it with ⌘C. Markdown and HTML can show the rendered page. Use **Open in Default App** to edit a file in another app. Videos and `.scope` files open in your Mac's default app when you choose them.

Press ⌘⇧F or use Search in Explorer to find words across a folder. **File contents** lets you match case, search whole words, use a regular expression, and include or skip files by pattern. Pick a result to see the matching line. Pin it to keep the file open while you look at other matches.

Explorer updates the folders you have expanded while the tree is visible. The viewer refreshes when an open file changes or you return to the window. It waits briefly during a burst of saves and tries to keep your place. An HTML page runs its scripts again when it reloads, so an open form or filter can reset.

HTML runs its scripts inside a restricted preview. It can use nearby styles, scripts, and images. The page cannot call Vorkspace commands, read arbitrary files, or fetch URLs from scripts. When you return to the HTML tab or window, the viewer checks the nearby files the page used. Use **File → Reload File** to reload the page and its linked files at any time.
