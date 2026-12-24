# Native page design

Search uses the compact controls in `crates/vorkspace-desktop/src/controls/page.rs`. The Search view owns its query, navigation and background work.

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

Secondary text uses the palette's foreground at 60% opacity. Dividers use 10%, hover fills 5%, and selected rows 10%. Tabs use flat labels with a 2 px underline for the active section. Primary actions use the existing filled button style. Destructive actions and success or warning states use the theme's semantic colors. Provider marks retain their recognizable brand colors.

Filter fields blend into the toolbar when idle. The shared `search_frame` applies a 5% fill only while its input has focus, including keyboard focus. Opening a document page does not focus its filter. Ordinary form fields use `field_frame` and retain their visible input treatment.

Use the shared action, icon action, primary, secondary, tab, row and empty-state helpers instead of reproducing their metrics in a page. Enabled controls participate in keyboard navigation and show focus. A disabled appearance does not replace validation in the action owner.

## Settings

Settings uses Providers as the layout reference. The navigation groups are **App** and **Agents**. Each page has one title and a short description. Group headings identify related controls. Row descriptions explain a setting's effect, limitation or prerequisite.

`settings/widgets.rs` owns the card, group, row and selector styles: 12 px card corners, 16 px horizontal and 14 px vertical row padding, 13 px labels, 12 px supporting text, and 32 px between groups. Content is centered at up to 1024 px wide. Labels sit left of controls. Rows stack in narrow panes while simple switches remain beside their labels.

**Shortcuts** filters the built-in keyboard reference by command, group or key. **General → Project notifications** controls categories within a project. Reenabling a category applies to new requests.

Appearance settings adjust sidebar opacity, blur and main pane glass. One wallpaper applies to regular and Bot chats. The preview and chat panes share prepared images for the current wallpaper. Changing opacity, scope or pane size reuses the same image. Replacing or clearing it releases the cached effects.

## Layout and continuity

Search opens in a tab or split. Focusing an existing pane retains its query. The layout keeps the project associated with a file result. A project change rebuilds the file index while preserving the scope and query. General Search offers recent conversations, files and open projects for an empty query. The File contents scope shows folder-specific filters and waits for a query.

Project navigation stays on the left. Each Bot has a right-hand document panel with access to Bot settings. A 316 px lane fits beside the normal 832 px chat column at 1,148 logical pixels of Bot pane width. In smaller panes the top-right button or Bot face opens an overlay. Escape, an outside click or opening a resource dismisses it. A document opens beside the Bot when space permits, otherwise in its own tab.

See [the plain-English companion](eli5/native-pages.md) for the visible behavior.
