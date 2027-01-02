# What a Bot can do

Tell Chief what you want to build. Chief can keep the task or assign it to an existing teammate. The owner can open several sessions for different parts of the job. You can follow the work without passing messages between them.

## Share folders once

Go to **Settings → Filesystem** and choose **Add folder**. Every Bot and working session on that team can use the folders you share, including teammates who join later. You can chat with Chief before sharing anything.

You can name the folder you want to work in. Otherwise the team starts with the first available one. If a drive is disconnected, reconnect it to use that folder again.

Finish or stop active turns before removing a folder. **Remove** keeps the files on disk and the conversation history in Vorkspace. To continue a session based there, share the folder again. If the parent folder is still shared, the team can still reach everything inside it.

Bots have built-in tools for looking up work and making changes. A Bot that can only read cannot use those tools to make edits. Your coding tool’s own permissions still apply. Shared folders control where work starts and where tools can normally write. They do not hide every other file on your computer. **Full access** can change anything you can. The other modes keep changes to the shared folders, temporary folders and build caches, which prevents accidents but is not a lock. In **Auto**, Codex can ask before doing something bigger, such as a commit or an install. Coding tools also need temporary files, saved sign-in information and some build caches.

## Follow tasks and sessions

A **task** describes a result you want. For example, Chief might create a task to add offline search, assign it to a teammate and record what needs to pass before it is done. An **epic** groups related tasks, such as offline search, syncing and conflict handling.

When you click **Start** on the task, Vorkspace asks its owner to begin. You can follow along in that Bot’s chat. The message only names the task. Your unsent text and files stay put.

A **session** is a conversation with a coding tool. The owner might use one session to build the search index and another to test it. Both belong to the same task. Their results return automatically. The owner checks the work and records the outcome on the task. A teammate then puts the task up for review, and you or Chief mark it done. You can open the task later to see who did what and which checks passed. If the Bot goes back to the same session for another check, you still have one conversation and you can see both runs. A long work log opens with the most recent entries.

The work log shows tables and lists in notes. Choose **Full report** to read a longer update or **Open chat** to visit the Bot who sent it. **Copy note** copies the saved text even when you see only the first line.

**Settings → Execution** lets you choose how many working sessions can run at once. The starting limits are six for the team and three for each Bot. Extra work waits for a free place. Urgent tasks go first. Changing the limit leaves current work running. You can always talk to Chief directly.

If you stop a working session or cancel it while it waits, its Bot gets the news. It needs a new message from you to start more sessions on that task. Other work that was already running or waiting can finish.

Longer conversations can also show a short to-do list above the message box. Click its title to fold it down to the current step. The finished list stays in the chat.

To change a detail while a Bot is working, tell it in the same chat where you asked for the work. For example, “On T-7, I meant ten pictures in total.” If Chief assigned it to a teammate, Chief can pass the change along. You can read what the Bot passed along under **Follow-up** in the working session. Choose **Show more** for a longer message. A Bot can pass along another change once the session confirms the last one. You still get the final report in the original chat.

## Let Chief organize the team

You can ask for a session with a particular model by its short name, such as “luna”. If that could mean more than one model, the Bot sees the full names and picks one before any work starts.

Chief starts with room for five teammates. If someone would be useful over time, Chief can suggest a hire in your conversation. Each proposal explains the role and shows the model, effort and access the teammate will use. Changing Chief’s settings later leaves that offer as shown. To grow beyond the budget, Chief also needs to explain why the existing team cannot cover the work. You decide whether to approve it. A proposed teammate can start only after you approve the hire.

Each teammate has a name, a conversation and its own memory. You can open that conversation whenever you want. To retire a teammate, finish outstanding work first and confirm the archive.

Reply directly to Chief in chat. You can also find every conversation waiting for you under **Needs you** on Home. Answer before changing that task’s status or owner. A teammate who still owes a report can finish it before the work changes hands. Your coding tool may also ask you to approve an action.

## Add something to your personal list

You can ask Chief to add one action item, with a date and time if you like. Chief can’t browse the list or change an item once it’s there. You can choose **Send to Bot** to share a single item yourself.

## Send a message to another Bot

You can ask one Bot to check something with another. Their replies return automatically. When a teammate starts a session on a task Chief assigned, the progress note stays on the task. Chief gets the report when the work comes back, or hears sooner about a blocker. For other questions you may see a first reply and a later report. Each request keeps its own results. When a Bot is busy, messages wait or join its current conversation if the coding tool supports it.

If delivery is uncertain, check the recipient’s conversation before sending the same request again. If you stop a Bot, outstanding reports wait until its next turn finishes.

## Come back to ongoing work

Each Bot keeps its instructions, memory and conversation. The folder named after a Bot points to its own files. Vorkspace checks that shortcut before using it. A scheduled habit gets a separate session. Your chat gets the final report and stays quiet when the Bot has nothing to report. Accepted work can continue after you quit. Vorkspace reconnects or shows the saved result when you return. New habit runs start while the app is open. If the app was closed or your Mac was asleep for too long, the run shows as **Missed**.

## Run a Habit when a file changes

Turn on **Only when changed** in the Habit’s settings and choose a text file in a shared folder. The first scheduled check remembers the file. Later checks start work when its contents change. Use a file no larger than 256 KiB. Hidden files and linked files or folders are unsupported.

When a Habit edits the file it watches, Vorkspace remembers edits it can identify so the Habit skips its own work. If a script keeps changing the file and Vorkspace can’t tell who did it, the Habit pauses for review after two consecutive runs. Check the script and choose **Retry change** when you’re ready.

If a run fails or its result is unclear, inspect what happened before choosing **Retry change**. Vorkspace checks the file again. **Run now** ignores the file check and leaves the saved comparison alone. A different file starts with a fresh comparison.

## Follow a request’s work

Request history keeps the messages and sessions that belong to a request together. You can inspect the original request and saved answer while those messages remain available.

[Technical guide](../agent-access.md)
