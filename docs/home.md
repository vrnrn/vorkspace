# Home and decisions

Choose **Home** in the rail, use **⇧⌘H**, or close the last tab. Home is the view shown when no pane is selected. Visiting it keeps open tabs, splits and drafts in place. A fresh workspace opens here with one main Bot, **Chief**. Launching a fresh workspace starts no provider conversations.

**Needs you** lists each conversation that needs a response once. A row shows the Bot or session name and the number and kinds of requests. A working session can show its owner, Task number and session title. Select a row to open that conversation. Opening a row sends nothing. If you already have the chat open, you can respond there immediately.

Choose **Activity** for team history, optional team reviews, earlier requests and recent sessions. Vorkspace reads that history only while Activity is open.

## Start with Chief

Choose **Ask Chief** or open Chief from the sidebar and describe the outcome you want. You can discuss an idea before granting any folder access. When you want the team to work with files, choose **Add folder…** or **Settings → Filesystem**. All Bots and sessions share those folders. Opening a saved workspace preserves its team and main Bot selection.

Chief’s instructions distinguish conversation from actionable work. Discussion and planning can stay in chat. For implementation, Chief looks for an existing Task or creates one, then keeps ownership or assigns one teammate. Independent deliverables can share an Epic. A Bot can investigate problems within the requested scope and record unrelated discoveries for later. The backlog does not run on its own.

| Open | What you can inspect |
| --- | --- |
| **Tasks** | The outcome, owner, status, acceptance criteria, dependencies, work log and linked sessions on each ticket. Choose **Epics** to see related Tasks together. |
| **Sessions** | The underlying provider conversations. One Task may involve several sessions. A standalone chat can exist without a Task. |
| **Home → Activity → Bot requests** | The original message, individual session results and replies that reached the requesting Bot. |
| **Home → Activity → Recent sessions** | Shortcuts to conversations you can reopen directly. |

Bots use separate working sessions so you can keep talking to Chief. The default limits are six concurrent working sessions overall and three per Bot. Adjust both under **Settings → Execution**. Extra work queues until a slot opens. Reducing a limit allows existing work to finish. Idle sessions use no slots.

Chief can send a ticket owner a short request and separate technical notes. **Show details** expands those notes. Replies return to Chief automatically. **Show report** expands a long reply and **Copy** copies its full text. Open **Teammates** in Chief’s Sessions panel to inspect a participating Bot’s chat. Chief’s card shows pending teammate replies. While a request has outstanding sessions or teammate replies, Vorkspace keeps routine progress notifications quiet. Questions, failures and replies to unrelated requests stay visible. Use the Task itself to check verification and completion. A session can return a report while the ticket remains open.

Open **Home → Activity** and use the menu on Chief’s card to pick another main Bot or **Clear main Bot**. **Choose main Bot** restores the shortcut. Renaming preserves identity. Changing the main Bot leaves earlier conversations and drafts with their original owners.

## Review a proposed hire

Chief can propose a permanent teammate when repeated work justifies keeping that expertise. The initial budget is five teammates in addition to the main Bot. Chief’s **bots_create** tool and the **bots.create** app command both save a proposal for review. Neither action creates an active teammate, launches a session or blocks current work.

1. Review the recommendation above the message box in Chief’s chat. Check the specialty, rationale, provider, model, access and seat count. **Show supporting details** expands any additional evidence.
2. Choose **Hire** to add the Bot, or **Keep current team** to decline. A pending proposal survives restarting the app. Changing the main Bot or resetting its chat expires that proposal and records the change under **Team**. Switching back cannot revive it. Declining prevents the same name or specialty being proposed again for that request.
3. Expanding the team requires evidence from existing work and explicit approval. **Add a seat and hire** raises the budget to the displayed headcount and adds that teammate in one transaction. If another window fills the last seat, the app checks the new terms before accepting any decision.

**Home → Activity → Team** shows seat usage, recent decisions and archived Bots. To remove a teammate, open its settings, choose **Archive Bot…** and confirm. Finish or stop active work and collect outstanding replies first. Open tickets return to the main Bot. Scheduled habits stop while the Bot is archived. **Restore…** returns the same identity, memory, saved conversation and documents, with access to the current shared folders. Scheduled habits can run again. Restoring leaves reassigned tickets with their current owners.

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

**Home → Activity → Bot requests** groups working sessions and teammate replies under the user message that started them. The list tracks execution and report delivery separately. A failed or stopped session can still send a report. A finished session or a ready reply can still be awaiting delivery, unconfirmed or undelivered. When the requesting Bot stops its own session, it already knows the outcome and no report is needed. Expand a request to page through earlier attempts, preview a result or jump to its saved conversation. Home reads six rows at a time. For requests with more than fifty work items, it shows the size threshold and leaves individual progress to the detail view. A saved source that has changed or disappeared loses its link. Older work with no explicit origin remains in the original conversation.

For details, see [how requests and evidence are stored](data-storage.md#bot-request-history-and-evidence). Choose **Save as skill** on a successful session with an exact saved result to draft a [reusable skill](providers.md). The preview starts empty. Review the instructions and destination before saving, particularly in a shared repository. Closing the preview ends the opportunity to undo that save from Home.

## Run a team review

Use this optional flow when you want to choose reviewers and handpick excerpts for a lead. Chief handles ordinary assignments directly.

1. Choose **Home → Activity → Team goal**, select a shared folder and write the goal and completion criteria. Choose a named lead and one to three other Bots. Decide who should ask questions and save the goal.
2. Preview one worker or use **Preview for 3 workers** when three workers have the same pending assignment. The preview lists the recipients and shows the exact shared message. You can send it to the listed workers together. Each participant gets one read-only turn in its existing Bot conversation. Vorkspace passes the chosen folder and withholds its app-control tools. Prior conversation context remains available to that Bot.
3. Workers with outstanding questions appear under **Needs you**. Answer them in any order in their own chats. Return to **Activity** to inspect each completed report, select excerpts and check the whole message to the lead. Home includes up to 600 characters per selected report. When several workers have all reported and you have no selection, **Preview all** selects their excerpts and shows you the full message. Remove an excerpt to discard that preview. The lead receives the workers’ accounts of the choices in those excerpts. Private drafts, approvals and separate question histories stay out of the handoff. Vorkspace verifies the selected sources and outgoing text again before sending.
4. Compare the lead’s result against the saved evidence and choose **Close goal**. Use **End goal** to stop the round early. This keeps the record and requests cancellation of matching active turns. Work already performed may have taken effect.

By default, each worker can ask you directly. Turn on **Ask through Chief** when Chief is the lead to ask workers for options and consequences. Once you send the selected reports, the lead is asked to combine any remaining choices into one form with up to three questions. This is an instruction for that review. A provider can still ask directly or return a report without a form. Approvals always stay with the conversation that requested them.

Home checks every recipient before starting a group. If one chat has an unsent draft or a conflicting turn, you can resolve it or preview the other workers individually. After launch, each Bot has its own delivery state, Stop control and outcome. Check these states before starting another review.

**Review again** opens an editable copy of a finished goal with the same folder, participants, criteria and question preference. Save it to create a new round. It carries over no selected excerpts or answers. Each Bot still uses its regular conversation, so say explicitly when it should ask for a new choice.

Opening a preview brings the text into view. Return does not submit the message while the text itself has focus. Each review uses [narrower provider settings](providers.md#team-review-access) for that turn.

Saving a goal starts no provider work. If delivery is uncertain, inspect the conversation before deciding what to do. Reopening Home never resends an assignment. Up to twenty goals can be open at once. Activity shows three goals per page with open goals first. Choose **Older** and **Newer** to move through the archive. Returning from a review keeps your place.

## Recurring work

Use **Only when changed** in a Bot’s [Habit settings](agent-access.md#habits-and-saved-context) to check a file in a shared folder on a schedule. The first successful check saves a baseline. A later change can trigger a turn. Local schedules follow real minutes, so a repeated hour may match twice and a skipped hour has no matching time.

[Plain English guide](eli5/home.md) · [Shared folders and Bots](folders.md) · [Provider CLIs](providers.md)
