# Home and decisions

Choose **Home** in the sidebar, use **⇧⌘H**, or close the last tab. Home is the view shown when no pane is selected. Visiting it keeps open tabs, splits and drafts in place. A fresh workspace has one main Bot, **Chief**, and opens with [setup](setup.md) in front of Home. After you skip it, **Finish setup** opens it again. Use **Set up providers** to check the available models, then **Add folder** to share a folder. **Add a teammate** is optional. Launching a fresh workspace starts no provider conversations.

Enter your name in **Settings → Profile** to personalize the greeting. Your Bots also receive it with each turn. Leave it blank to omit the name. Home picks a greeting when you arrive and keeps it while the page updates. The date follows the local calendar.

The logo at the top of the sidebar sums up your work from any page. It reads `vorkspace_` with the sidebar open and `v_` when it is collapsed. Its underscore stretches while a session or Bot is working. It turns sand when something needs you or a result needs checking, pink when a session has failed, and sage when everything has finished and a reply is still unread. The most urgent state wins, and VoiceOver reads it out. Open the failed or finished session to clear it. The logo only shows status, so clicking it does nothing. With **Reduce motion** on, the underscore stays still at its longer length while work runs.

Each Bot in the sidebar lists its running sessions under its name, with the time since each was created. Sessions waiting for you come first, then the longest running. Click one to open it. A Bot with more than four shows three and counts the rest. Queued sessions appear once they start, and a finished one leaves the list. With the sidebar collapsed, a dot marks a Bot whose sessions are running.

**Needs you** lists each conversation that needs a response once. A row shows the Bot or session name and the number and kinds of requests. A working session can show its owner, Task number and session title. Select a row to open that conversation. Opening a row sends nothing. The Dock badge, notifications and Bot avatars count the same requests, including questions, hires and reports that need a decision. If you already have the chat open, you can respond there immediately. Closing a notification hides it in this window. The request stays in the chat and on Home until answered.

**To read** lists sessions and Bot chats that finished while you were elsewhere. A Bot’s own chat appears under its name. Routine teammate updates that go straight to the main Bot stay out of the list. Failures come first, followed by **Check result** when the runner could not confirm the outcome, then unread replies. A loaded session shows the next step, such as signing in, or the start of a completed reply. Opening a session clears its row and its share of the logo’s colour. The workspace saves each unread outcome, so restored tabs can show their status before the chat loads. If you skipped setup, Home shows only **Get started** until you finish it, share a folder or start a session.

Press **⌘J** for **Next Waiting Session** from anywhere. It opens requests first, including saved Bot questions, hiring requests and report decisions. Then it follows the order of **To read**. A request you leave unanswered stays on Home, and the next press moves past it. The command is also in the command palette and the **View** menu.

A failed session or Bot chat offers recovery above the composer. **Continue** asks the provider to go on from where it stopped. It appears when the provider conversation exists. If the failed turn started with your message, **Edit prompt** puts that message and its files back in the composer for review. If you reopen the app, an interrupted reply still offers these actions when it belongs to your latest accepted message. Stopping a run, making a newer send attempt or receiving a failed background report prevents an old prompt from resurfacing. Neither appears while the composer holds a draft or delivery still needs checking. If a send may have reached the provider, check the chat first. **Restore a copy** puts the saved message in an empty composer without sending. **Keep draft** saves an editable copy of a message still in the composer. **Dismiss** leaves an unrelated draft alone. If saving that choice fails, Vorkspace tries once more in the background. **Retry save** repeats only the local write and keeps the latest draft text. Notifications and VoiceOver say that the session failed, and the success sound does not play.

**Active tasks** links to up to five open tickets that have moved beyond the backlog or have a live or queued session. **View all** opens the board. Use **Sessions** to reopen conversations and **Analytics → Execution** to inspect earlier Bot requests.

## Personal action items

While the list is empty and Home is busy, **Action items** shrinks to a single line. Choose **Add item** to save a one-line reminder. **Today** and **Tomorrow** fill the date, or enter a date as `YYYY-MM-DD`. The time field accepts local times such as `14:30`, `2:30 pm` or `2 pm`. A time on its own means today. A date without a time stays current through the end of that day. The label highlights overdue items. A deadline does not launch work or schedule a notification.

Scroll inside the list to reach older entries. Select the text or the due date to edit or delete an item. Check it off to hide it, then use **Show completed** to see it again or reopen it. **Send to Bot** lets you choose a recipient. The app sends only that item and any due date and time to the Bot’s chat. It keeps the item open and preserves existing chat drafts.

You can also ask Chief directly, “Put ‘Review the index recovery tests’ on my list for tomorrow at 2:30 pm.” Chief receives confirmation that the item was added. The [Bot commands](agent-access.md#personal-action-items) provide no way to read the list, change or complete existing items, delete them or send them on. Adding an item starts no task, session or alert.

## Analytics

**Token activity** shows the current calendar year for all providers. Choose **Daily**, **Weekly** or **Cumulative** and hover to see the value. The **API cost** card shows an estimate by provider. Open its period menu and choose **Today** to see the local day so far compared with yesterday. The period carries between Home and Analytics. Click the total or choose **Analytics** above Settings.

- **Usage** shows the year to date or compares the last 1, 7, 30 or 90 local calendar days with the preceding interval of equal length. For **Today**, the chart shows yesterday for comparison. The totals and breakdown cover only today. Filter by provider, switch the chart between tokens and API cost, and break down the total by Bot, task, epic, model, day or cache category. Select a row for details.
- **Execution** shows Bot work slots, the queue, system CPU, memory pressure and Bot request history. **Edit limits** opens the execution settings. The monitor samples while this view is visible. When chats need a response, **Needs you** beside the Analytics heading returns to Home.
- **Model pricing** shows the source, date and standard USD rates per million tokens. While Home or Analytics is in use, the app checks [the pricing file](../pricing/models.json) on the `main` branch of `vrnrn/vorkspace` at most once per day automatically. **Refresh prices** checks immediately. The request sends no usage or chat data. If the file is unavailable, invalid or older, the app keeps the last valid prices or uses the bundled rates. New rates recalculate past estimates.

Use **Pause queue** in **Analytics → Execution** to hold new working sessions across windows and restarts. Running sessions can finish and Bots can still chat, send reports and queue work. **Waiting sessions** lists the oldest requests first. Open a task there to inspect or cancel a queued session. Choose **Resume queue** on Home or in Execution to start eligible sessions according to their priority, dependencies and your existing limits. If a change cannot be saved, the queue keeps its previous state. Use **Retry pause** or **Retry resume** on the same control. Saving the requested state in another window also clears the retry.

**Bot work slots** counts sessions started for work by Bots. **Running work** also lists direct chats and other activity. Select a session title to open that conversation. Expand its process count to inspect the tools it started. Session CPU and memory totals each require a reading from every process. CPU is measured per core, so one session can exceed 100%.

While a working session is queued or running, the composer shows its status. The ticket ID opens the task. **Ask** opens the chat of the Bot that started this session, even if the ticket changed hands. Neither shortcut sends or transfers draft text. You can still attach files to your draft with **+**. The model is shown for reference until the work ends.

The app counts recorded usage in saved conversations. Cache hits are reads divided by all input tokens. When Codex reopens a session, its last reading restores the context indicator. Only requests for the current turn add to the cost.

Claude reports running token counts by model. Vorkspace saves the latest counts with the turn and charges only the increase for that Claude session. This includes subagents and follow-up replies from background work. A counter reset starts a fresh count. If Claude only supplies the main reply’s usage, or Vorkspace resumes a thread without a saved count, the estimate covers only that reply. The first per-model totals establish a starting point for later replies.

Working sessions link to tickets by ID. A message in a Bot’s own chat counts toward a task only when its saved origin identifies a single ticket. Other activity stays in **No linked task**. **Cost per task** averages spending in the period on linked tickets currently marked done. It is unavailable if those tickets include unpriced tokens.

These are API equivalents, independent of your subscription or invoice. Estimates exclude fees and discounts. Missing rates leave the token counts visible and the corresponding costs out of the total. A dash in Model pricing means the provider publishes no separate rate for that category. In the pricing file, use an empty `cacheWrite` object for OpenAI models without separate write rates, including the long-context tier if present. Where the app cannot tell which requests crossed a long-context threshold, it flags the estimate and uses the standard short rate.

## Start with Chief

Choose **Ask Chief** or open Chief from the sidebar and describe the outcome you want. You can discuss an idea before granting any folder access. When you want the team to work with files, choose **Add folder…** or **Settings → Filesystem**. All Bots and sessions share those folders. Opening a saved workspace preserves its team and main Bot selection.

Chief’s instructions distinguish conversation from actionable work. Discussion and planning can stay in chat. For implementation, Chief looks for an existing Task or creates one, then keeps ownership or assigns one teammate. Independent deliverables can share an Epic. A Bot can investigate problems within the requested scope and record unrelated discoveries for later. The backlog does not run on its own.

| Open | What you can inspect |
| --- | --- |
| **Tasks** | The outcome, owner, status, acceptance criteria, dependencies, work log and linked sessions on each ticket. Choose **Epics** to see related Tasks together. |
| **Sessions** | The underlying provider conversations. One Task may involve several sessions. A standalone chat can exist without a Task. |
| **Analytics → Execution → Bot requests** | The original message, individual session results and replies that reached the requesting Bot. |

Bots use separate working sessions so you can keep talking to Chief. The default limits are six concurrent working sessions overall and three per Bot. Adjust both under **Settings → Execution**. Extra work queues until a slot opens. Reducing a limit allows existing work to finish. A queued session shows what it is waiting for, and **Cancel** on its Task withdraws it. Idle sessions use no slots.

Chief can send a ticket owner a short request and separate technical notes. **Show details** expands those notes. Replies return to Chief automatically. **Show report** expands a long reply and **Copy** copies its full text. Open **Teammates** in Chief’s Sessions panel to inspect a participating Bot’s chat. The menu beside **Ask Chief** shows pending teammate replies. While a request has outstanding sessions or teammate replies, Vorkspace keeps routine progress notifications quiet. Questions, failures and replies to unrelated requests stay visible. Use the Task itself to check verification and completion. A session can return a report while the ticket remains open.

Open **Home** and use the **…** menu at the top to pick another main Bot or **Clear main Bot**. When no main Bot is selected, use **Choose main Bot** or **Main Bot and team history** to select one. If everyone is archived, **Team history** still lets you restore a Bot. Renaming preserves identity. Changing the main Bot leaves earlier conversations and drafts with their original owners.

## Review a proposed hire

Chief can propose a permanent teammate when repeated work justifies keeping that expertise. The initial budget is five teammates in addition to the main Bot. Chief’s **bots_create** tool and the **bots.create** app command both save a proposal for review. Neither action creates an active teammate, launches a session or blocks current work.

1. Review the recommendation above the message box in Chief’s chat. Check the specialty, rationale, provider, model, access and seat count. **Show supporting details** expands any additional evidence.
2. Choose **Hire** to add the Bot, or **Keep current team** to decline. A pending proposal survives restarting the app. Changing the main Bot or resetting its chat expires that proposal and records the change in **Team history**. Switching back cannot revive it. Declining prevents the same name or specialty being proposed again for that request.
3. Expanding the team requires evidence from existing work and explicit approval. **Add a seat and hire** raises the budget to the displayed headcount and adds that teammate in one transaction. If another window fills the last seat, the app checks the new terms before accepting any decision.

The **…** menu at the top of Home includes **Team history** when there are decisions or archived Bots. To remove a teammate, open its settings, choose **Archive Bot…** and confirm. Finish or stop active work and collect outstanding replies first. Open tickets return to the main Bot. Scheduled habits stop while the Bot is archived. **Restore…** returns the same identity, memory, saved conversation and documents, with access to the current shared folders. Scheduled habits can run again. Restoring leaves reassigned tickets with their current owners.

## Review a decision

When Chief needs a decision, a saved question appears above the message box in Chief’s chat. Choose **Reply** to focus the box and send a normal message. If there are several requests, use the numbered arrow to switch between them. Chief can link the question to a Task. The ticket then shows **Needs input** and records the question. A successful reply adds a log entry confirming you answered, keeping the text of the answer in chat. Drafting a reply, closing the tab or restarting the app leaves the question open. The provider must accept a human reply in that chat before waiting reports can continue. Resolving a hire or approving a provider action leaves the question untouched. If you reset the chat before replying, Vorkspace closes the question and marks a linked Task that still needs input as **Blocked**.

Provider questions and permissions appear in the Bot chat, working session or standalone session that requested them. If several chats need answers, the banner opens Home. The Home badge counts individual requests, so one row can account for several. Select the question or approval group in chat and use **Next** to cycle through requests of the same kind. Returning to a live form in the same window preserves its draft. Opening the request reveals the chat even if you left only its attached file visible. In a short split, scroll the message area to reach all the choices and buttons.

- Use **Allow once** or **Deny** after inspecting the command and requested access. **Allow for this chat** appears for supported session grants. Opening the chat or pressing Return on the approval group does not approve an action.
- A single form can collect several answers. **Find unanswered** jumps to the first unfinished question. **Skip all** skips the entire form. Use **Pause timer** for one optional question. A provider can still finish or withdraw it.
- Tab moves between controls, arrow keys move between single-choice answers, and Space or Return activates a focused button. During reconnection, Vorkspace waits for the runner to confirm the request. A replacement turn or changed form needs fresh review. Quitting can discard unsent form answers.
- If a provider refuses a finished report before accepting it, **Retry delivery** appears in the receiving Bot’s chat. Resolve the reported problem first. For example, close the same Codex thread in the other client. Retrying delivery keeps the completed session and the draft in place. An unconfirmed delivery requires checking the conversation first.

## Read a wide table

Tables in chat fit the available width when the columns stay readable. When a table extends past the edge, the footer shows where more columns are hidden. Click a chevron to move across the table or scroll horizontally. The indicator updates as you scroll or resize the pane.

## Follow a request

**Analytics → Execution → Bot requests** groups working sessions and teammate replies under the user message that started them. The list tracks execution and report delivery separately. A failed or stopped session can still send a report. A finished session or a ready reply can still be awaiting delivery, unconfirmed or undelivered. When the requesting Bot stops its own session, it already knows the outcome and no report is needed. Expand a request to page through earlier attempts, preview a result or jump to its saved conversation. The list reads six rows at a time. For requests with more than fifty work items, it shows the size threshold and leaves individual progress to the detail view. A saved source that has changed or disappeared loses its link. When the app cannot confirm that a report arrived, the requesting chat offers **Mark received** and **Send again**. It never sends the report again by itself.

For details, see [how requests and evidence are stored](data-storage.md#bot-request-history-and-evidence).

## Recurring work

Use **Only when changed** in a Bot’s [Habit settings](agent-access.md#habits-and-saved-context) to check a file in a shared folder on a schedule. The first successful check saves a baseline. A later change can trigger a turn. Edits Vorkspace recognizes as the Habit’s own output do not trigger a repeat. Local schedules follow real minutes, so a repeated hour may match twice and a skipped hour has no matching time.

[Plain English guide](eli5/home.md) · [Shared folders and Bots](folders.md) · [Provider CLIs](providers.md)
