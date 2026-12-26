# Projects and Bots

Vorkspace has one main window. Its rail lists the Bots and one **Tasks** entry for work you start yourself. A task is an ordinary project conversation. The project picker selects the Explorer root and the working folder for new project conversations. Existing conversations keep their working directories.

## Tabs and splits

The title strip shows all open tabs in one order. A project switch can change focus without hiding tabs. Selecting a conversation selects its project. A Bot has one chat and one tab identity, independent of the project picker. A split can hold chats from different folders, and the focused pane selects the project. An open file keeps its original path when you change projects.

Drag a tab down onto the view to split it. The highlighted half shows where it lands. Dragging the tab on screen splits it with the tab you visited last, which is named in the other half. **Split Right** and **Split Down** in a tab’s menu do the same. Drag a pane’s header back to the strip to give it its own tab. A side-by-side split needs 420 px for each pane. Panes without focus are dimmed.

Drop a pane on another pane’s title to share its spot. The titles sit side by side and a click shows that pane. Drag a title to move that pane alone, or the grip to move every pane in the spot. Dropping one shared spot on another merges them. A spot holds panes and never another split, so a tab that already has several panes cannot be dropped on a title.

Closing a tab selects its right neighbor, then its left. Close Others and Close All Tabs operate on the visible strip. Closing the last tab leaves a composer in the selected project. Closing the window hides it. The Dock icon restores it. Quit exits the interface. The runner keeps ownership of accepted work and Vorkspace reconnects on reopening.

## Task panel

The panel on the right sits under the title row and follows the active pane. For a Bot, or a task that Bot started, it lists the Bot’s tasks and, on a second tab, its documents. For anything else it lists the tasks you started without a Bot, across all saved projects. Working and blocked tasks come first, then the latest. A working task shows its current to-do step or tool. A Bot’s finished task shows the first line of its result.

**Tasks** in the rail opens a blank task beside your own list, reusing an empty one in the current project. Search, filters, multiple selection, renaming, pinning, deleting and dragging to a split all work from the panel. The button at the top right, or ⌥⌘B, shows or hides it. It docks while the chat keeps enough room. Splits take that room first. When the panel cannot dock, the button opens it over the chat.

## Work in a chat

Each turn shows its work in order. Thinking appears in full. Every step takes one line, with the lines an edit changed or a failed command’s exit code at the end. Click a step to open its numbered diff, full command or arguments. Its **Output** line opens the result. Work stays open while a turn runs and folds behind **Worked for** when it ends. Click that line to open or close it. **Settings → Chat → Keep finished work open** leaves it open. **Chat width** on the same page keeps each chat and its message box in a centred column or stretches both across the pane.

Vorkspace keeps up to 64 KB of changes for each call. Edits recorded by earlier versions show what their saved arguments still hold.

## Conversation folders

Pin tasks for quick access or group them in saved folders. Use the conversation’s folder action to create a folder, move the conversation to one or make it unfiled. Each project has its own folders. Bot folder actions apply to conversations in the requested assigned project.

## Folder assignments

Open a Bot’s settings to add existing projects or choose folders from disk. Only saved assignments join the project list. Selecting a project never grants a Bot access to it. Each Bot owns its ordered folder list. Removing a folder from one Bot leaves the files, project, conversation, and other Bots’ assignments alone.

The first folder is primary. **Make primary** moves a folder to the front and preserves the order of the others. Removing the primary promotes the next folder. Project actions need at least one assignment. They use the primary by default and accept another assigned path or a unique folder name. Use full paths for duplicate names. A Bot keeps its own stable home for its provider session.

Assignments guide the app’s project commands and provider context. Provider permissions and macOS access controls still apply. Changing the list does not revoke an already running process’s permissions.

## Storage and lifecycle

The app saves one layout that includes tab order, splits, active selection, the project list and preferences. Bot assignments live in the roster. Remove the folder from Bot settings to withdraw an assignment. **Remove from list** in the project’s actions closes its tabs and hides its tasks, and keeps every conversation. Open the folder again to bring them back. Project deletion removes confirmed conversations and their folder memberships from the app. Both need the project’s work to be stopped, its files closed and its folder removed from any Bot. Deletion checks Bot assignments and conversation ownership again when it commits. The project folder and its files stay on disk.

[Plain English guide](eli5/projects.md) · [Agent commands](agent-access.md)
