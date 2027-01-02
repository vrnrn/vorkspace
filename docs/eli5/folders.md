# Give the team folders and follow the work

You can start by talking to Chief. When the team needs files, open **Settings → Filesystem → Add folder**. Choose the folders once and every Bot on the team can work in them. [Other teams](teams.md) have their own. **⌘O** takes you back to the same settings.

For example, add the folders for your app and its server. Then tell Chief, “Let people edit a document offline. Make sure the server keeps both copies if two people change the same paragraph.”

## See what Chief is doing

Open **Tasks** on the left. A task is something you want done, like saving edits while offline. Chief can own it or ask another Bot to take it. The task shows who owns it, what counts as finished and what the team has done so far.

- **List** lets you find a task by name or number. Pick an owner to see one Bot’s work.
- **Board** groups tasks by what’s happening. Open a waiting task to read what’s blocking it.
- **Epics** group tasks that belong together. An offline editing epic could include saving drafts, merging edits and testing reconnects.

Choose **New task** to write down the work. If you see **Add folder to start…**, choose a folder for the team and go back to your task. When you’re ready, click **Start**. Its owner gets a message in chat. Anything you were typing stays in the box. If another task has to finish first, click its name to see what’s left.

Choose **Show older activity** at the bottom of a long log to keep reading. Switch to Home and back to the Tasks tab to pick up where you left off.

If a Bot attached a file under **Artifacts**, click its name to look at it. For example, you can read a test log right inside Vorkspace. Clicking a built app shows it in Finder without starting it. You can still copy any reference.

In a session, the task number takes you to the full task. If you’re editing something, your draft stays open until you save or cancel it. To see exactly what a Bot asked the session to do, expand the line with its name, like **Instructions from Chief**. **Copy instructions** also includes the rules Vorkspace sent to the session.

Open **Sessions** to see the actual conversations with Codex, Claude Code and other providers. One task might need a session to change the app and another to test it. Click the task number beside a session to return to the work log. A finished session means the Bot has a result to check. When a teammate thinks a task is finished, it asks for a review. Only you or Chief can mark it done, and **Mark done** on the task does that.

You can read a queued or running session. A queued one says what it is waiting for, and you can cancel it from its task. Talk to Chief if you want to change direction while the Bot is working. Use **Settings → Execution** to adjust how many sessions can run at once.

If several tabs start with the same words, hold the pointer over one to read its title and see which Bot worked on it. While a Bot is working, you can see the effort level chosen for that session at the bottom.

If finished work is crowding the tab bar, right-click a tab and choose **Close Finished Bot Tabs**. Your current tab stays open. You can find the others again in **Sessions**.

Press **⇧⌘H** to [see who’s waiting](home.md). Click a name and answer in that chat. Home also appears when you close the last tab.

## Browse files and conversations

The folder picker above the files chooses which folder you see. It also sets where new conversations start. Use **⌘N** to start one yourself. Changing this choice leaves the team’s access alone.

Click a Bot to see its conversations and documents on the right. The checklist button shows its assigned tasks. Press **⌥⌘B** to hide or show the panel. You can pin conversations and group them into folders inside the app without moving any files on your Mac.

Drag a tab onto a chat or choose **Split Right** to see two things side by side. Drop a pane onto another pane’s title to stack them. Click the titles to switch. **⌘W** closes a tab. **⇧⌘W** hides the window. Click the Dock icon to bring it back.

## Remove a folder

Choose **Remove** in **Settings → Filesystem**. Your files and old conversations stay where they are. The change applies to the whole team. Check for a shared parent folder too, since sharing it still gives the team access to everything inside it.

## See what’s running

Click **Analytics** above Settings and choose **Execution**, or use **View → Running Work**. Expand a session to see its tools, CPU use and memory. **Stop tool** stops that tool and its children. **Stop** ends the current turn and keeps the chat. Leave **Execution** to stop sampling.

[Technical guide](../folders.md)
