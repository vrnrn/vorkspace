# Native page design

Notes, Automations and Search use the compact native page controls in `crates/vorkspace-gpui/src/controls/page.rs`. These helpers own presentation; each page retains its own data, navigation, editing and asynchronous work.

An automation editor saves against the revision it opened. Changes from another pane or window require Reset before the older editor can write or start a run. Typing during a save remains in the editor for the next save. Run now uses the same saved definition that was validated when the run receipt was written.

## Sizing and hierarchy

Dimensions are logical pixels and follow the app's UI scale. Pages inherit the app font, palette and `vorkspace_ui::radius` corner scale. Buttons and fields use `CONTROL`, code/editor containers use `CONTAINER`, cards and panes use `SURFACE`, and dialogs use `MODAL`.

| Element | Size |
| --- | --- |
| Toolbar | 36 px high |
| Button, search field, icon action frame | 28 px high |
| Action icon | 14 px |
| Page title | 20 px text, 26 px line height, semibold |
| Control or row label | 13 px text, 20 px line height |
| Secondary text | 12 px text, 18 px line height |
| Document editor and general body text | 14 px text, 22 px line height |
| Flowing Markdown prose | 14 px text, 24 px line height |
| List width | 280 px default; resizable lists clamp to 240–420 px |
| Detail content | At most 1024 px wide, centered |
| Detail padding | 24 px; 16 px in narrow pages or panes |
| Control, inset content and card corners | 6 px, 8 px and 12 px |

Use gaps from 4, 8, 12, 16 and 24 px according to the hierarchy. Rows grow for their content; a fixed toolbar height does not constrain document titles.

Secondary text uses the palette's foreground at 60% opacity. Dividers use 10%, hover fills 5%, and selected rows 10%. Tabs use flat labels with a 2 px underline for the active section. Primary actions use the existing filled button style. Destructive actions and success or warning states use the theme's semantic colors. Provider marks retain their recognizable brand colors.

Filter fields blend into the toolbar when idle. The shared `search_frame` applies a 5% fill only while its input has focus, including keyboard focus. Opening a document page does not focus its filter. Ordinary form fields use `field_frame` and retain their visible input treatment. The Notes list uses the standard **+** toolbar action to create a note.

Use the shared action, icon action, primary, secondary, tab, row and empty-state helpers instead of reproducing their metrics in a page. Enabled controls participate in keyboard navigation and show focus. A disabled appearance does not replace validation in the action owner.

## Settings

Settings uses Providers as the layout reference. The navigation groups are **App** and **Agents**. Each page has one title and a short description. Group headings distinguish related sets of controls; a single card does not repeat the page title or introduction. Row descriptions explain a setting's effect, limitation or prerequisite rather than restating its label.

`settings/widgets.rs` owns the card, group, row and selector styles: 12 px card corners, 16 px horizontal and 14 px vertical row padding, 13 px labels, 12 px supporting text, and 32 px between groups. Content is centered at up to 1024 px wide. Labels sit left of controls; rows stack in narrow panes while simple switches remain beside their labels. The Notes summary selectors use the same controls and account-scoped model catalog as Providers, retaining effort capabilities alongside model names.

## Layout and continuity

Pages and individual resources participate in the workspace tab strip and split layout. Separate note tabs keep independent editors and reading positions. Reopening the same note focuses its existing pane. Pinned resource tabs omit the library list. Reopening a resource already tiled beside a project-bound pane restores that layout’s project and working copy before configuring the view. Authenticated workspace commands validate every sibling before reopening a layout. Standalone Search rebuilds its file index when the working copy changes, retains its query and scope, and opens file results against the directory that produced them. With an empty query, Search lists recents for the selected scope: started, unarchived conversations by last update, the most recently opened files that still exist in the index, and open projects. They use the same rows and keyboard navigation as results and follow session updates while the page is visible.

A Bot's document list opens workspace panes from a rounded floating island within the Bot pane; the sessions a Bot starts are listed in the rail's Sessions section with its name. The island collapses before it would compress the normal chat column: its breakpoint is the shared 832 px transcript/composer column plus the 316 px island lane, currently 1,148 logical pixels of Bot pane width. A top-right button or the Bot face opens the collapsed island. The compact overlay closes when a resource opens, on Escape, or when dismissed outside it. The island header is titled Changes, with a settings icon. Below it are the files the Bot's latest turn edited or wrote, read from that turn's completed tool rows (a failed or cancelled edit is not listed, and a patch lists every file it changed); clicking one opens the file, and a new turn starts the list empty. Launched sessions follow: those the Bot started within the last 24 hours, by the start time saved on the launch. A launch with no saved start time, such as one recovered from history or saved by an older build, is not listed. Documents show the three most recently updated; a Bot without documents shows one line instead. The chevron expands the list to the pane's bottom and makes it scrollable; the bottom chevron restores the compact view. The island uses pane opacity plus 20 percentage points, capped at 100%. Habits live in Bot settings. Bot appearance is edited only during creation or through the pencil on the settings avatar; the sidebar menu links to settings.

Project navigation stays on the left, and the collapsed rail and navigation strip use the same shell background. Workspace tools open from the sidebar, shown with the top bar's folder toggle; hovering over a rail icon or the rail edge never opens a sidebar preview. All content panes use the existing split limits and keyboard navigation.

Side-by-side lists and documents use `detail_pane` for the document's left edge, with the workspace's 12 px top and bottom corners. The list does not draw a second straight divider over that curve. In single-column layouts, the workspace frame supplies the outside corners. Resizable note lists highlight the detail pane’s curved border while hovered or dragged. Their wider drag target stays transparent.

Notes and Automations use each pane’s allocated width for the 900 px single-column breakpoint, or the window viewport when shown standalone. Narrow navigation preserves the selection and draft.

## Documents

Notes use `markdown::Document` for authored Markdown. Each page owns scrolling. **Preview** renders the note and **Source** opens the shared native input editor with the storage format’s byte limit. The selected tab has an underline.

`notes.rs` owns navigation, titles, tags and text. SQLite stores the notes. Dropping the first image saves the note with its image reference. A failed image import leaves an untouched draft unsaved. Hiding Notes in **Settings → General** keeps saved notes on disk.

See [the plain-English companion](eli5/native-pages.md) for the visible behavior.
