# Where your work lives

Vorkspace keeps its chats, settings, Bots and pasted images in `~/Library/Application Support/Vorkspace Local/format-10/`. Your files stay where you put them. Claude Code, Codex and omp keep their own conversation history and sign-in details.

New builds keep using the same folder. If you point Vorkspace at a file that isn’t its database, it leaves the file alone and tells you.

## Trying a build

Run `npm run dev -- --dev-data` to keep test chats and settings in `~/Library/Application Support/Vorkspace Local Development/format-10/`. The ordinary development command uses the desktop folder. Both use your existing CLI sign-ins.

## Chief and teammates

A new workspace starts with Chief. If you change your main Bot or remove all your Bots, Vorkspace remembers. Closing a tab keeps the conversation and its replies. A question from Chief stays in chat until your answer goes through, even if you quit and reopen the app. An older message arriving late cannot answer a new question. Removing Chief’s conversation closes its unanswered question and withdraws its pending hiring proposals.

## Messages and scheduled work

The message box tries to remember your latest draft. You can still send if autosave fails. If a provider refuses a message, it returns to the box so you can edit it and try again. If you start another draft while a message is sending, the earlier send cannot clear your new work. When Vorkspace cannot tell whether the provider got a message, check the conversation before sending it again. Vorkspace never repeats it automatically.

Work the provider has already accepted can continue after you quit. Reopen Vorkspace to see the result or return to a turn that is still running. If the Mac or the background runner crashes, the last part of an unfinished answer may be missing. The app starts scheduled Habits while it is open and keeps each Bot’s schedule and recent run results with its Bot files. Reports appear in the Bot’s chat. The report list loads titles and summaries. Opening a report loads its contents. When a Bot finishes, its cards appear in chat. If you quit between saving a report and seeing its card, the app can finish posting the card when you reopen it. When you bring the window back, a renamed report shows its new title in chat without changing the old messages. Sending a message does not attach the Bot’s saved reports.

For a Habit that checks a file, Vorkspace remembers a fingerprint and status rather than a copy of the file. These survive reopening. When the Habit edits that file, Vorkspace remembers the result it can verify. An edit you make after the run can still start the next one. A failed or unclear run waits for you to review it before retrying. Using **Run now** does not change the remembered file state.

## Home and Analytics

Vorkspace saves your name and personal checklist locally. Bots are told your name when they work, so their provider sees it. It also remembers where you left [setup](setup.md) until you finish or skip it. Chief can add an item when you ask, but can’t browse your list. It adds up token counts from your saved chats. Deleting a chat can change your totals. Only the public price file comes from GitHub. Your conversations and usage stay out of that request.

## Request history

Each task keeps its owner, progress, checks and a list of the sessions that worked on it. You can close a chat or remove a session and still read that work log. If Chief asks you about a task, the answer stays in your chat. The log shows that you replied.

Changing the shared folder list keeps existing chats and files. Each team’s name, lead and folders are saved together with your Bots. Archived Bots keep their memory and history. You can restore them from **Home → … → Team history**.

Request history remembers which working sessions and Bot messages belong to a request. It keeps small summaries and links to the exact saved messages. It does not copy all their conversations. Continuing a chat keeps the old evidence available. **Analytics → Execution** can show multiple runs of the same session, so retries and their reports stay visible. Editing or deleting its source can remove the preview, and deleting a conversation removes its related history links.

[Technical guide](../data-storage.md)
