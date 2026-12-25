# Architecture

## Workspace and navigation

`vorkspace-desktop` owns startup, navigation and product interactions. It restores the selected store and layout before opening the main window. `AppCore` maintains app-level services such as the shared store, Bot roster and settings writer across individual views.

`Workspace` stores one tab order and a split tree for each split tab. It remembers the focused pane when a tab is selected again. Project chats, Bot chats, Bot documents, file views and Search have stable identities. Selecting a project changes the Explorer root and the working folder for new chats. Existing chats keep their own folder. Each Bot keeps one chat across its assigned folders and uses its primary folder for project actions by default. [Projects and Bots](projects.md)

Moving a pane or closing its tab changes the layout. Stop requests cancellation of the active turn. Closing the main window hides it, and the Dock icon brings it back. Quit ends the interface. The local runner can finish accepted work and save it after Quit.

## Conversations and the runner

Send offers the current draft to the runtime. Each conversation has one autosaved draft, and the offer carries its message ID so an acceptance cannot clear later typing. A busy provider may accept another input through its native protocol. If it cannot, the message stays available in the composer. Stop is a separate action.

The desktop starts an on-demand local runner for the selected database. The runner admits one active turn per conversation, owns provider processes and pipes, and commits their output and delivery status. The desktop observes that work and can reconnect on launch. The runner records dispatch before provider input. A connection loss can leave delivery unconfirmed, so repeating that message requires an explicit decision. [Data storage](data-storage.md)

Codex, Claude Code and omp own their credentials, conversation context and continuation. Vorkspace stores the session reference and the display transcript. Each new turn runs in a fresh provider process. A follow-up can resume the CLI’s existing conversation. The transport bounds its encoded output and can wake its readers when a detached tool holds a pipe open. [Providers](providers.md)

Operator checks the calling Bot, active turn and current access before performing app actions. A direct Bot message enters the recipient’s ordinary or live-input send path and returns its delivery result to the sender. The app schedules Habits while open. Each occurrence has a separate provider conversation, and its durable receipt supports recovery of the outcome and report. [Agent access](agent-access.md)

## History and files

SQLite stores ordered transcript blocks and uses revisions to protect committed history. A conversation loads its ten most recent turns and reads earlier ones from storage when scrolling or following a search result, including while a turn is running. A long chat therefore does not stay in memory in full. Hidden, settled chats beyond a small cache release their rows and load them again when shown. A handoff reads the earlier turns it needs in the background. Find (⌘F) searches the whole conversation, newest message first, and loads earlier turns when a match needs them. It covers project chats. Incoming changes can be combined within a frame. Status-only updates can leave transcript layout alone.

Explorer watches its visible, expanded directories. Quick Open and Search use bounded, cancellable walks. Explorer opens the shared Search pane for file contents. Search builds only the visible result rows and nearby scroll margin. File panes support source and rendered previews. Local HTML runs in an isolated WebKit view with a limited resource policy. [File viewer](file-viewer.md)

## Rendering and accessibility

VorkUI provides windowing, input and text layout. It draws the visible tree through Metal and schedules frames when content changes or an animation needs them. Interface scale uses the same logical geometry for paint, input and accessibility. The macOS layer handles system integration such as filesystem events and the launch-time updater.

VorkUI exposes window controls and content to VoiceOver through AccessKit. Tabs, common actions and Send support keyboard focus. Markdown exposes semantic paragraphs and actionable links in reading order. The app reads Reduce Motion at launch and on activation. Spoken notices cover turn completion and requests for input.

[Repository map](repository.md) · [Plain English guide](eli5/architecture.md)
