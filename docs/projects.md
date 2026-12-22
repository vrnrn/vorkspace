# Projects and Bots

Vorkspace has one main window. Its rail lists the Bots and sessions available across the saved projects. The project picker controls Explorer, Changes and where to start a new project session. A Git worktree selection narrows the checkout for that project. Existing sessions retain their execution directories.

## Tabs and splits

The title strip shows all open tabs in one order. A project switch can change focus without hiding tabs. Selecting a conversation selects its project. A Bot has one chat and one tab identity, independent of the project picker. If a Bot shares a split with a project session, reopening the split restores its project context. A file review stays tied to its project and checkout.

Closing a tab selects its right neighbor, then its left. Close Others and Close All Tabs operate on the visible strip. Closing the last tab leaves a composer in the selected project. Closing the window hides it. The Dock icon restores it. Quit exits the app.

## Folder assignments

Open a Bot’s settings to add existing projects or choose folders from disk. Only saved assignments join the project list. Selecting a project never grants a Bot access to it. Each Bot owns its ordered folder list. Removing a folder from one Bot leaves the files, project, conversation, and other Bots’ assignments alone.

The first folder is primary. **Make primary** moves a folder to the front and preserves the order of the others. Removing the primary promotes the next folder. Project actions need at least one assignment. They use the primary by default and accept another assigned path or a unique folder name. Use full paths for duplicate names. A Bot keeps its own stable home for its provider session. Its Minions use the parent’s assignments.

Assignments guide the app’s project commands and provider context. Provider permissions and macOS access controls still apply. Changing the list does not revoke an already running process’s permissions.

## Storage and lifecycle

The UI saves one layout, including tab order, pane trees, active selection, project list, and preferences. Bot assignments live in the roster. The settings writer coalesces queued changes, and a project archive commits its layout before publication. Archive hides a project while retaining its conversations and Bot assignments. Remove the folder from Bot settings to withdraw an assignment. Project deletion checks the roster and conversation ownership again at commit. It never removes the folder from disk.

[Plain English guide](eli5/projects.md) · [Agent commands](agent-access.md)
