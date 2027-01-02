# Shared folders, tasks and sessions

Use **Settings → Filesystem → Add folder** to choose one or more folders on your Mac. **File → Manage Folders…** and **⌘O** open the same settings. Each saved folder and its contents are available to every Bot and working session on the team, including Bots you add later. With [several teams](teams.md), each one has its own list on the same page. You can chat with Chief before adding any folders.

The folder picker above Explorer selects what to browse and where a new session starts. Switching folders leaves the shared list alone. Each existing session keeps its working directory. When two folders have the same name, give Chief the full path.

**Remove** updates the shared list for everyone. It leaves files, task history and saved conversations intact. Opening an old conversation does not add its folder back. If another shared folder contains that path, it still covers the contents. To resume work that needs an unshared folder, add the folder again in Settings.

The list configures Vorkspace and the context it passes to providers. Provider permissions and macOS access controls still apply. Changing the list cannot recall permissions from a process that is already running.

## Start with Chief

Tell Chief the outcome you want. Chief can keep the task or give it to a teammate. An owner can open several working sessions, continue an existing one and log results on the same task. Questions and approvals appear in the requesting conversation. [Home](home.md) lists the conversations waiting for you. Use **⇧⌘H** to visit Home while keeping your tabs open.

| View | What it shows |
| --- | --- |
| **Tasks → List** | Tasks across all folders. Search by ID, title or description and filter by owner, status, epic and priority. |
| **Tasks → Board** | The same tasks grouped by stage. Waiting includes blocked tasks, requests for input and reviews. Closed includes completed and cancelled tasks. |
| **Tasks → Epics** | Related tasks and overall progress. Cancelled tasks are counted separately. Open an epic to see its tasks or add one. |
| **Sessions** | Provider conversations across folders. Filter by Bot or provider, search for a session or task ID, and use the task ID beside a session to return to the task. |

Hover over a session tab to see its title. A Bot session also shows the owner and task number when available, including after the work finishes. The footer uses the session’s own model or provider name and its saved effort setting.

Right-click a tab and choose **Close Finished Bot Tabs** to clear other sessions whose Bot received a successful result. The command appears only when eligible tabs are open. It leaves your current tab, drafts, pinned or unread sessions, follow-ups, files and split panes in place. If a result is too old to verify, its tab stays open. Closing a tab preserves its history in **Sessions**.

**New task** saves the work for later. Choose an owner, add requirements and list any tasks that must finish first. If the team has no shared folders, **Add folder to start…** opens **Settings → Filesystem**. Adding a folder leaves the ticket ready for you. Click **Start** on the saved task to ask its owner to begin. Vorkspace sends the task number to the owner’s chat and leaves any unsent draft there. If a dependency is unfinished, the task shows what it is waiting for. Open that dependency to see its progress.

**Edit** changes the task. **Add note** records a comment and can include an artifact reference, even while a Bot is working. The work log opens at the newest entries. Use **Show older activity** to read earlier pages. You can switch to Home and return to the open Tasks tab without losing your place. **Mark done** closes the task once its dependencies are complete and its running sessions have stopped.

Under **Artifacts**, click a local file to read it in Vorkspace. Directories, app bundles and formats that need another app are revealed in Finder. Relative paths are checked against all shared folders when you click. If two folders contain different files with the same relative path, use the full path in a new note. The copy button always copies the original reference.

When a Bot delegates work, the session starts with a compact assignment. Click the task number to open its requirements and work log. If the task editor is open, the link waits until you save or cancel your edits. Expand **Instructions from** the Bot to read the brief it sent for that session. **Copy instructions** copies the complete instructions sent to the provider, including the working rules.

A session is a provider conversation, such as a Codex or Claude Code session. You can open an independent conversation with **New session** or **⌘N**. A session ending leaves the task open for its owner to verify. A teammate then moves it to **In review**. You or Chief mark it done. Removing a conversation keeps its task and log.

## Follow a Bot’s work

The right panel follows the focused pane. Select a Bot or one of its sessions to see that Bot’s working sessions and **Documents**. The checklist button opens **Tasks** filtered to that Bot. Elsewhere the panel shows the sessions you started directly. **⌥⌘B** or the upper-right button shows and hides the panel. It opens over the chat when there is too little room to dock.

A queued session is already reserved for the Bot. Its row says what it is waiting for, such as another task. Open the task and choose **Cancel** to withdraw it. The Bot is told. You can inspect it while it waits and follow its work as it runs. Send an additional message after the Bot finishes. For changes to the task while work is in progress, talk to Chief. **Settings → Execution** controls how many working sessions can run at once in total and per Bot. Direct conversations stay available.

Select a step in the conversation to see a diff, full command or arguments. **Output** shows the result. Finished steps fold under **Worked for**. To leave them expanded, turn on **Settings → Chat → Keep finished work open**. The same page lets you change the chat width.

Pin conversations for quick access, or use their folder action to group them. Conversation folders are saved per working directory and organize chats inside Vorkspace. They do not move files or change shared access.

Under **Analytics → Execution** or **View → Running Work**, expand a session to inspect its tools, CPU and memory. **Stop tool** stops that tool and its children. **Stop** ends the turn and keeps the chat. The monitor stops sampling when you leave Execution.

## Tabs and splits

The tab strip keeps one order across folders. Selecting a session can change the current folder while other tabs and open files keep their paths. A Bot has one chat and one tab identity across all folders.

Drag a tab down onto a pane or choose **Split Right** or **Split Down** from its menu. The highlighted half shows where it will land. A side-by-side split needs 420 px for each pane. Drag a pane’s header back to the strip to give it its own tab.

Drop one pane on another’s title to share that spot. Click the titles to switch. Drag a title to move one pane or the grip to move all panes in the spot. A spot cannot contain another split.

**⌘W** closes the current tab and selects the right neighbor, then the left. Closing the last tab shows Home. Closing the window hides it. The Dock icon restores it. If you quit with an accepted turn still running, Vorkspace reconnects to the runner when you reopen it.

[Plain English guide](eli5/folders.md) · [Agent commands](agent-access.md)
