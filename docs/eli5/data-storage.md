# Where your work lives

Vorkspace keeps its chats, settings, Bots and pasted images in `~/Library/Application Support/Vorkspace Local/format-10/`. Your project files stay where you put them. Claude Code, Codex and omp keep their own conversation history and sign-in details.

When the data format changes, Vorkspace starts with a fresh folder automatically. Your previous folder stays on disk. If you chose your own database path, you can choose a new empty folder when the old format no longer opens.

## Trying a build

Run `npm run dev -- --dev-data` to keep test chats and settings in `~/Library/Application Support/Vorkspace Local Development/format-10/`. The ordinary development command uses the desktop folder. Both use your existing CLI sign-ins.

## Messages and scheduled work

The message box tries to remember your latest draft. You can still send if autosave fails. If a provider refuses a message, you can edit it and try again. If you start another draft while a message is sending, the earlier send cannot clear your new work. When Vorkspace cannot tell whether the provider got a message, check the conversation before sending it again. Vorkspace never repeats it automatically.

Work the provider has already accepted can continue after you quit. Reopen Vorkspace to see the result or return to a turn that is still running. If the Mac or the background runner crashes, the last part of an unfinished answer may be missing. The app starts scheduled Habits while it is open and keeps each Bot’s schedule and recent run results with its Bot files. Reports appear in the Bot’s chat. The report list loads titles and summaries. Opening a report loads its contents. When a Bot finishes, its cards appear in chat. If you quit between saving a report and seeing its card, the app can finish posting the card when you reopen it. When you bring the window back, a renamed report shows its new title in chat without changing the old messages. Sending a message does not attach the Bot’s saved reports.

[Technical guide](../data-storage.md)
