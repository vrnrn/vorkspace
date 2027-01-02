# Native page design

Search uses the compact controls in `crates/vorkspace-view/src/controls/page.rs`. The Search view owns its query, navigation and background work.

## Sizing and hierarchy

Dimensions are logical pixels and follow the app's UI scale. Pages inherit the app font, neutral dark palette and `vorkspace_ui::radius` corner scale. Buttons and fields use `CONTROL`, source previews use `CONTAINER`, cards and panes use `SURFACE`, and dialogs use `MODAL`.

| Element | Size |
| --- | --- |
| Toolbar | 36 px high |
| Button, search field, icon action frame | 28 px high |
| Action icon | 14 px |
| Control or row label | 13 px text, 20 px line height |
| Secondary text | 12 px text, 18 px line height |
| Flowing Markdown prose | 14 px text, 24 px line height |
| Control, inset content and card corners | 6 px, 8 px and 12 px |

Use gaps from 4, 8, 12, 16 and 24 px according to the hierarchy. Rows grow for their content; a fixed toolbar height does not constrain document titles.

Secondary text uses the palette's foreground at 60% opacity in Search, 62% in Settings and 65% in shared page captions. Dividers use 10%, hover fills 5%, and selected rows 10%. Tabs use flat labels with a 2 px underline for the active section. Primary actions use the existing filled button style. Destructive actions and success or warning states use the theme's semantic colors. Provider marks retain their recognizable brand colors.

Filter fields blend into the toolbar when idle. The shared `search_frame` applies a 5% fill only while its input has focus, including keyboard focus. Opening a document page does not focus its filter. Ordinary form fields use `field_frame` and retain their visible input treatment.

Use the shared action, icon action, primary, secondary, tab, row and empty-state helpers instead of reproducing their metrics in a page. Enabled controls participate in keyboard navigation and show focus. A disabled appearance does not replace validation in the action owner.

## Settings

Settings uses Providers as the layout reference. The navigation groups are **App** and **Agents**. Each page has one title and a short description. Group headings identify related controls. Row descriptions explain a setting's effect, limitation or prerequisite.

`settings/widgets.rs` owns the card, group, row and selector styles: 12 px card corners, 16 px horizontal and 14 px vertical row padding, 13 px labels, 12 px supporting text, and 32 px between groups. Content is centered at up to 1024 px wide. Labels sit left of controls. Rows stack in narrow panes while simple switches remain beside their labels.

**Profile** contains the optional name used in the Home greeting. Its single-line field saves as you type. When requests are waiting, **Needs you** in the Settings sidebar opens Home without answering any of them.

The workspace writer keeps the latest layout, preferences and unread marks together. If a write fails, it releases the database lock and tries again after 250 ms with the newest pending changes. A persistent failure offers **Retry save**. This retries the local write without repeating a chat request.

**Shortcuts** filters the built-in keyboard reference by command, group or key. **General → Notifications** alerts you when a Bot or task finishes or needs input, in any folder.

Appearance settings adjust sidebar opacity, blur and main pane glass. Menus, dialogs and notices blur what is behind them.

## Layout and continuity

Home, Analytics, Tasks and Sessions use `shell/page.rs`. The content column is at most 1,160 logical pixels wide. The page inset is 32 pixels, or 16 below 690 pixels of available width. Page titles use 24 px type on a 32 px line. Cards have 20 px padding and a 16 px gap. At narrower widths the date moves under the greeting and cards stack. The period menu floats over the grid so the surrounding cards keep their position. Under 720 pixels, Usage and Execution group their four figures into pairs and let the labels wrap.

Waiting requests remain accessible from Home. On pages with a visible link to those requests, a persistent notice would cover the page controls. In chat, notices appear below the tabs and clear of the docked Sessions panel. Closing a notice hides only the displayed requests in this window. The badge and the original forms stay active. If the provider reuses a request ID on a later turn, the new request can appear again.

The title bar Search button and ⌘K open a fixed page. Escape, ⌘W or clicking the button again restores the previous tab or Home. Only an explicit request to place Search in a split creates a pane. Reopening Search retains its query. The layout keeps the folder associated with a file result. A folder change rebuilds the file index while preserving the scope and query. General Search offers recent conversations, files and shared folders for an empty query. The File contents scope shows folder-specific filters and waits for a query.

[Home](home.md) shows waiting conversations first, active tickets, a separately scrollable checklist and usage. The top menu holds the main Bot choice and team history. Cards stack when the available width is small. **Analytics** above Settings opens a fixed page with **Usage**, **Execution** and **Model pricing**. Home and Analytics keep the tab strip intact.

Home, Tasks, Sessions and Bots are on the left. Each Bot has a right-hand document panel with access to Bot settings. A 316 px lane fits beside the normal 832 px chat column at 1,148 logical pixels of Bot pane width. In smaller panes the top-right button or Bot face opens an overlay. Escape, an outside click or opening a resource dismisses it. A document opens beside the Bot when space permits, otherwise in its own tab.

An empty Bot chat uses the large welcome face. After the first message, the face and name share a compact row above the scrollable conversation. The row is 48 logical pixels high, capped at 40% of the available space for short panes. Find hides it.

When a provider sends four or more short, bold progress updates in a single reasoning message, the transcript shows the latest and a count of earlier updates. The chevron opens the full message in place. Find opens it automatically for a hit. Ordinary prose, links, user messages and answers stay intact.

In Bot replies, standalone task numbers like T-12 link to the corresponding ticket. Right-click for **Open T-12** or **Copy Task ID**. Formatting happens when the transcript prepares a row. Opening the link looks up the current ticket, so rendering a message never needs a board read. The transcript leaves code, quoted blocks, existing links and the saved message alone. Ordinary sessions don't infer task links.

## Composer

The microphone focuses the current editor and asks AppKit to start macOS Dictation. The app handles the resulting text through its normal text input path. It does not record audio or send the draft.

Hover over the context ring for a preview or click to keep the panel open. The breakdown belongs to the latest context reading. Codex reports counts for input, cached tokens, output and reasoning when available. The app subtracts cached and reasoning tokens from their parent rows to avoid double counting. Claude can provide a local estimate with expandable categories and a read-only auto-compaction threshold. Free space excludes the compaction reserve. Deferred tools sit outside the used total. If the provider supplies only totals, those are all the panel shows.

See [the plain-English companion](eli5/native-pages.md) for the visible behavior.
