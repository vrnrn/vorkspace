# Shared folders, tasks and sessions

Use **Settings → Filesystem → Add folder** to choose one or more folders on your Mac. **File → Manage Folders…** and **⌘O** open the same settings. Each saved folder and its contents are available to every Bot and working session, including Bots you add later. You can chat with Chief before adding any folders.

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

A task records an outcome and has one owner. Open it to see its description, acceptance criteria, dependencies, linked sessions, artifacts and work log. **Mark done** closes it. **Edit** changes the task. **Add note** records a comment and can include an artifact reference. You can add one at any time, even while a Bot is working. **New task** creates a record without starting a provider. Ask Chief to begin the work when you want it carried out.

A session is a provider conversation, such as a Codex or Claude Code session. You can open an independent conversation with **New session** or **⌘N**. A session ending leaves the task open for its owner to verify. A teammate then moves it to **In review**. You or Chief mark it done. Removing a conversation keeps its task and log.

## Follow a Bot’s work

The right panel follows the focused pane. Select a Bot or one of its sessions to see that Bot’s working sessions and **Documents**. The checklist button opens **Tasks** filtered to that Bot. Elsewhere the panel shows the sessions you started directly. **⌥⌘B** or the upper-right button shows and hides the panel. It opens over the chat when there is too little room to dock.

A queued session is already reserved for the Bot. Its row says what it is waiting for, such as another task. Open the task and choose **Cancel** to withdraw it. The Bot is told. You can inspect it while it waits and follow its work as it runs. Send an additional message after the Bot finishes. For changes to the task while work is in progress, talk to Chief. **Settings → Execution** controls how many working sessions can run at once in total and per Bot. Direct conversations stay available.

Select a step in the conversation to see a diff, full command or arguments. **Output** shows the result. Finished steps fold under **Worked for**. To leave them expanded, turn on **Settings → Chat → Keep finished work open**. The same page lets you change the chat width.

Pin conversations for quick access, or use their folder action to group them. Conversation folders are saved per working directory and organize chats inside Vorkspace. They do not move files or change shared access.

## Tabs and splits

The tab strip keeps one order across folders. Selecting a session can change the current folder while other tabs and open files keep their paths. A Bot has one chat and one tab identity across all folders.

Drag a tab down onto a pane or choose **Split Right** or **Split Down** from its menu. The highlighted half shows where it will land. A side-by-side split needs 420 px for each pane. Drag a pane’s header back to the strip to give it its own tab.

Drop one pane on another’s title to share that spot. Click the titles to switch. Drag a title to move one pane or the grip to move all panes in the spot. A spot cannot contain another split.

**⌘W** closes the current tab and selects the right neighbor, then the left. Closing the last tab shows Home. Closing the window hides it. The Dock icon restores it. If you quit with an accepted turn still running, Vorkspace reconnects to the runner when you reopen it.

[Plain English guide](eli5/folders.md) · [Agent commands](agent-access.md)
