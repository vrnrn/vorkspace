# Architecture

## Workspace and navigation

`vorkspace-desktop` owns startup, navigation and product interactions. It restores the selected store and layout before opening the main window. `AppCore` maintains app-level services such as the shared store, Bot roster and settings writer across individual views.

`Workspace` stores a single tab order and a split tree for each split tab. It remembers the focused pane when a tab is selected again. Standalone chats, Bot chats, Bot documents, file views, Tasks, Sessions and Search have stable identities. The folder picker changes the Explorer root and default working directory for new conversations. Existing sessions keep their locations. Each Bot has one primary chat across the [shared folders](folders.md). The saved filesystem list is independent of Explorer selection and restored tabs.

## Work ownership

A task is the durable record of an outcome. An epic groups related tasks. A task can exist before its first working session and survives closing or removing that session. The primary Bot conversation owns coordination, ticket edits and communication with teammates. A working session is a separate provider conversation with its own history. It has no Bot control connection. The app instructs Bots to use working sessions for hands-on changes. Whether a model follows those instructions is distinct from the app’s permission checks.

The store checks the current owner, originating request, permissions and dependencies before recording work. Session allocation, ticket activity, queue entry, chat card and command receipt commit together. A serialized writer admits queued work by priority and age under the limits in **Settings → Execution**. The app checks the session’s message identity, working directory and owner’s permissions before dispatch. The provider result updates the log. Only an explicit ticket edit closes the work. See [Bot actions](agent-access.md) and [storage](data-storage.md).

Moving a pane or closing its tab changes the layout. Stop requests cancellation of the active turn. Closing the main window hides it, and the Dock icon brings it back. Quit ends the interface. The local runner can finish accepted work and save it after Quit.

## Conversations and the runner

Send offers the current draft to the runtime. Each conversation has one autosaved draft, and the offer carries its message ID so an acceptance cannot clear later typing. A message that starts a turn moves into the transcript right away. Its saved draft stays until the CLI accepts it, and a refusal returns it to the composer. A busy provider may accept another input through its native protocol. If it cannot, the message stays available in the composer. Stop is a separate action.

The desktop starts an on-demand local runner for the selected database. The runner admits one active turn per conversation, owns provider processes and pipes, and commits their output and delivery status. The desktop observes that work and can reconnect on launch. The runner records dispatch before provider input. A connection loss can leave delivery unconfirmed, so repeating that message requires an explicit decision. [Data storage](data-storage.md)

Codex, Claude Code and omp own their credentials, conversation context and continuation. Vorkspace stores the session reference and the display transcript. Each new turn runs in a fresh provider process. A follow-up can resume the CLI’s existing conversation. The transport bounds its encoded output and can wake its readers when a detached tool holds a pipe open. [Providers](providers.md)

Operator checks the calling Bot, active turn and current access before performing app actions. A direct Bot message enters the recipient’s ordinary or live-input send path and returns its delivery result to the sender. The app schedules Habits while open. Each occurrence has a separate provider conversation, and its durable receipt supports recovery of the outcome and report. [Agent access](agent-access.md)

## Chats on another Mac

`vorkspace-desktop --remote HOST` opens a read-only window over the saved chats of Vorkspace on another Mac. It opens no local database. The Mac’s own OpenSSH makes the connection with the person’s keys and host settings, so Vorkspace listens on no network port and stores no credentials. There is no terminal for a password or host key question. Connect once with `ssh HOST` first.

SSH starts a relay, which is the same executable on the other Mac. The relay starts that Mac’s runner if needed and passes frames between it and the window. It forwards only requests to read saved history. Both ends exchange internal types, so the relay refuses a window from a different build, identified by the executable’s linker UUID. The other Mac needs an existing database, because connecting never creates one.

The window first receives every saved session with its history revision, then each change. The runner notices commits from any process by checking SQLite’s data version, and it stays running while a window is connected. A change to the open chat reads its newest page again and extends the transcript in place. Text that the other Mac has not saved yet does not appear. Chats load ten turns at a time, as they do locally.

A lost connection leaves the loaded chat on screen and retries with increasing delays of up to 30 seconds. Every new connection begins with the full session list, so no missed change needs replaying. A missing app, missing data or a different build stops the retries and shows the reason. File paths in these chats can only be copied, because the same path on this Mac may be a different file.

## History and files

SQLite stores ordered transcript blocks and uses revisions to protect committed history. A conversation loads its ten most recent turns and reads earlier ones from storage when scrolling or following a search result, including while a turn is running. A long chat therefore does not stay in memory in full. Hidden, settled chats beyond a small cache release their rows and load them again when shown. A handoff reads the earlier turns it needs in the background. Find (⌘F) searches Bot chats and standalone sessions one conversation at a time. It reads earlier turns on demand, newest match first. A matching tool shows a highlighted excerpt while its full output stays folded. Incoming changes can be combined within a frame. Status-only updates can leave transcript layout alone.

Explorer watches its visible, expanded directories. Quick Open and Search use bounded, cancellable walks. Explorer opens the shared Search pane for file contents. Search builds only the visible result rows and nearby scroll margin. File panes support source and rendered previews. Local HTML runs in an isolated WebKit view with a limited resource policy. [File viewer](file-viewer.md)

## Rendering and accessibility

VorkUI provides windowing, input and text layout. It draws the visible tree through Metal and schedules frames when content changes or an animation needs them. Interface scale uses the same logical geometry for paint, input and accessibility. The macOS layer handles system integration such as filesystem events and the launch-time updater.

VorkUI exposes window controls and content to VoiceOver through AccessKit. Tabs, common actions and Send support keyboard focus. Markdown exposes semantic paragraphs and actionable links in reading order. The app reads Reduce Motion at launch and on activation. Spoken notices cover turn completion and requests for input.

[Repository map](repository.md) · [Plain English guide](eli5/architecture.md)
