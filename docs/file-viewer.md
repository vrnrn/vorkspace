# File viewer

Explorer starts closed in every new or restored window. Click the folder icon in the title bar or press ⇧⌘B to toggle it. Switching tabs keeps that choice until you close the window.

Open a file from Explorer, Quick Open (⌘P), Search (⌘⇧F for file contents), or a file link in a Bot conversation. The viewer opens in a workspace tab or split. A Bot link with a line and column takes you to that location in the source. Source supports syntax highlighting, folding where the language has folds, word wrap, Find (⌘F), and Copy (⌘C). Find supports matching case, whole words, and regular expressions. You can add a file and line reference from selected source to the originating chat.

Markdown and SVG have rendered and source views. Local HTML opens rendered with JavaScript enabled. Image previews support zoom and copying the original. Video and `.scope` files open in the macOS default application. Explorer also offers **Open in Default App** and **Reveal in Finder**.

## Finding text across files

Explorer opens the shared Search pane in **File contents** for its folder. The shortcut uses the focused folder. A Bot search keeps the Bot and its assigned folder attached to file results. Match case, whole words, regular expressions, and include and exclude patterns apply to file contents. The view lists up to 500 matches. Choose a result to preview its source location or use the pin button to keep the file open. **Files** also finds files by name.

## File updates

Explorer watches only visible, expanded directories, opening and closing watchers as the tree changes. Directory events trigger a coalesced reread of the affected directory. Quick Open and Search have separate bounded folder walks. Replacing a file query or changing a filter cancels the old search.

Each visible viewer watches its file and the containing directory, so it can detect both in-place writes and atomic replacements. It also checks for changes when the window regains focus or the viewer becomes visible again. Local HTML checks up to 256 previously requested assets at those times and reloads the page if any changed. During a burst of writes, the viewer waits briefly for a complete file and checks again within about a quarter second if writes continue. Automatic refresh keeps the source position, selection, and folds where possible. HTML also tries to keep its scroll position. A reload runs the page’s scripts again and can reset form inputs or other page state. Use **File → Reload File** for a fresh preview and a full reread of linked assets.

## Local HTML

The WebKit view uses an opaque iframe that permits scripts and a nonpersistent website data store. A Content Security Policy restricts resource requests and blocks script fetches, frames, and form submissions. The host cancels navigation away from the preview and does not install app message handlers. During an automatic refresh the containing page can transfer two numeric scroll offsets between frames within WebKit. Replacing the parent directory starts a fresh preview with a new directory handle.

The file's containing directory defines the base for relative assets. A custom WebKit scheme reads permitted stylesheets, scripts, images, fonts, and media from that directory and its descendants. Reads are bounded and use directory descriptors to reject symlinks and paths outside the asset directory. Hidden paths and other file types are unavailable. Generated Bot HTML reports use their own existing resource policy.

## Code

`crates/vorkspace-desktop/src/file_tools` owns the viewer, Explorer, and Quick Open. `crates/vorkspace-desktop/src/search.rs` owns Search and its file filters. `crates/vorkspace-core/src/files` owns bounded file reads and file lookup in shared folders. `crates/vorkspace-editor` provides Tree-sitter highlighting and folding, with bundled Lezer and CodeMirror support for fallback grammars and Find. `crates/vorkspace-macos/src/events` owns the file and directory watchers. `crates/vorkspace-desktop/src/native_view/html.rs` owns the WebKit host and local asset policy.
