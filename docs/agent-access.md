# Bot access to Vorkspace and provider tools

Chief and teammates use Operator, Vorkspace’s built-in app controls, during their own turns. Each Bot has a persistent identity, memory and conversation. A task records work the team owes you. A session is a conversation with Codex, Claude Code or omp. An epic can group related tasks.

## Shared folders

**Settings → Filesystem** lists the directories the entire team can work in. Adding a folder shares its contents with existing Bots, future teammates and working sessions. A Bot can still chat in its own private home with no folders shared. Sessions that work on your files need an available shared folder. An explicit working folder on first launch can seed the list. Opening an old conversation never grants its working directory.

The store resolves the selected directory to its absolute path, checks that it exists and deduplicates equivalent selections. A mounted volume can be unavailable temporarily. Its entry stays in Settings, and a new turn skips a missing or redirected root. Each session has one working directory and can use the other shared folders. The default is the first available folder. An action that accepts `cwd` can name a shared folder unambiguously or use an absolute path inside one. The runner checks the resolved directory against the saved list again before launching a provider.

To withdraw a folder, finish or stop active turns first. Each running CLI already has its permissions. Removing a folder preserves files, tasks and transcripts. A past session based there can resume after you share its directory again. If a parent directory is still shared, its contents remain accessible through that entry.

Folder sharing sets working locations and ordinary write access. The provider and access mode still govern tools and approvals. These controls do not isolate all file reads, connected services or a CLI you start yourself.

- Codex receives the current workspace roots on start, resume and each turn. Its own workspace-write sandbox covers the shared paths, the working directory and temporary folders. Committing, installing packages and network access fall outside it. In Auto, Codex can ask to run such a command and its reviewer decides. In Auto-accept edits, you decide. Read-only and Plan stay read-only.
- Claude Code and omp have no sandbox of their own. On macOS, every mode except **Full access** runs under a write policy. Writable turns can change the shared folders, the Git folder a linked worktree or subfolder belongs to, temporary folders, provider state and common build caches. A write elsewhere fails, and approving the command does not change that. Tools that start their own macOS sandbox fail too, so SwiftPM needs `--disable-sandbox`. Claude is told about these limits. Both providers receive the shared directories through `--add-dir`.
- **Full access** is not wrapped for any provider. It can write anywhere you can.

This policy guards against accidents. It is not a security boundary: a provider can still change its own configuration, which later sessions outside Vorkspace read.

## App permissions

The runner authenticates each call against the active session, the requested action and its current access. Planning and read-only turns can query the app. Only Bot conversations receive the credentials to coordinate work. Ordinary working sessions use their provider tools. A CLI can expose additional MCP tools and resources under its own configuration and approval rules.

Use the native Vorkspace tools first. Actions for Bots, user questions, epics, tasks and sessions have dedicated tools with underscores, such as `tasks_list` and `sessions_start`. For the other actions, use `app_read` for queries and `app_action` for changes. Both take an action and its input, for example `{"action":"memory.read","input":{}}`. These tools use the authenticated connection even when a provider restricts shell networking. The host checks the action and rejects changes through `app_read`.

When the tools are unavailable, run the executable supplied in the Bot context with `app ACTION --json '{...}'`. Use `--input FILE` or `--input -` for larger objects. The Bot context and `app --help` list actions and fields. A reply contains `ok`, `requestId` and the result or error. Keep the environment credentials private.

| Purpose | Actions and constraints |
| --- | --- |
| Find models | `models.list` returns available providers and models. Starting a session also accepts a short name when it can mean only one model, or the Bot’s own. Otherwise the error lists the IDs to choose from. |
| Coordinate teammates | `bots.list` reports specialties, availability and headcount. `bots.send` takes `to` and a conversational `message`. Include the assigned `ticket` when handing off work. Put technical context in `details`. |
| Work with another team | `bots.list` and `bots.send` cover the Bot’s own [team](teams.md). A lead also sees other leads under `otherTeams` and can message them while answering the user. Task and epic commands cover the Bot’s own team. |
| Ask for a decision | Only a team’s lead, called the main Bot here, can use `bots.create` to propose a hire or `user.ask` to ask a question in the main Bot’s chat. |
| Add a personal action item | The main Bot can use `home.add_item` on direct request. Existing items stay under the user’s control. |
| Manage work | `tasks.create`, `tasks.update`, `tasks.log`, `tasks.list` and `tasks.read` operate on tickets. `epics.create`, `epics.update` and `epics.list` manage groups of tasks. |
| Run a working session | `sessions.start` takes a `ticket`, `title` and `instructions`, with optional `cwd`, `harness` and `model`. `sessions.list`, `sessions.read`, `sessions.send` and `sessions.stop` operate on the Bot’s own sessions. |
| Organize conversations | `folders.list` and `folders.move` organize saved conversations. Only Settings can grant filesystem access. |
| Arrange the window | `workspace.list` returns panes and resize coordinates. `workspace.open` supports `tasks`, `sessions`, `session`, `bot`, `botDocument`, `search` and `file`. Use a session number for a conversation and a relative path for a file. Use `placement` with `targetPaneId` for splits. The other actions are `workspace.focus`, `workspace.move`, `workspace.detach`, `workspace.reorder`, `workspace.resize` and `workspace.close`. |
| Maintain Bot materials | `soul.read` and `soul.update` manage standing instructions. Updates require the current hash. `memory.*` manages facts and topics. `artifacts.*` manages documents. `chat.card` offers choices or suggests a habit. |
| Schedule recurring work | `habits.*` manages schedules or requests a run. A scheduled run can list its Bot’s habits. |

## Tasks

Task notes can include Markdown headings, lists, code and tables. **Copy note** copies the original text, including formatting. The board prepares formatting in the background as you open the work log or load an older page. Long or unusually complex notes stay readable as plain text.

Each task has one owner, a status, a priority and a dated work log. It can include acceptance criteria, dependencies, linked artifacts and an epic. The owner or Chief can log progress and update the task. You and Chief can reassign work and manage epics. A handoff waits for its sessions to finish, stop or be cancelled. Closing a task cancels its queued sessions, while running ones must finish or stop first. An assignment still waiting for its owner’s report cannot change hands. Answer a linked question in its original chat before changing the status, changing owners or archiving that teammate. A dependency must be complete before dependent work can proceed, and circular dependencies are rejected. If a dependency is cancelled, remove it to let the work continue. Only an open question from the main Bot marks a task **Needs input**. A teammate that is stuck uses **Blocked**.

**Start** on a task sends a direct request to the saved owner’s primary conversation. Vorkspace checks the current owner, revision, dependencies and session activity before sending. A pending question must be answered separately. The request identifies the ticket by ID. The owner reads the requirements and coordinates work through the same controls available in chat. The person’s draft and attachments stay in the composer.

Bots are instructed to keep the primary conversation available for discussion and coordination. Each owner starts one or more working sessions for implementation and verification. A session inherits its Bot’s access ceiling. It can use a different provider or model, and it has no independent Operator credentials. Each dispatch includes the current ticket title, description and acceptance criteria alongside the owner’s instructions. The work log and other conversations stay out of that snapshot. A habit does its work in its own session. It cannot use tasks or spawn working sessions, and its instructions say so. Each start, result and interruption is recorded separately from the task’s status. The owner checks the result and logs the outcome. Only you or the main Bot can mark a task done. A teammate sets its task to in review with the evidence, and the main Bot accepts it or sends it back.

`tasks.list` and `epics.list` sort by recent activity and return a total. Both accept `limit` and `offset`, defaulting to 50 results starting at 0, with at most 100 results per page. A task list can filter by `owner`, `epic` and `status` without loading the ticket logs into memory. `tasks.read` includes the latest 50 log entries in chronological order. Use `logOffset` to skip newer entries and `logLimit` to request up to 100. The response includes `logTotal` and `logOffset`.

**Settings → Execution** controls concurrent working sessions. The defaults are six overall and three per Bot. Each limit accepts 1 through 64. Higher priority work goes first, then older requests. Direct chats bypass this queue and idle history consumes no slots. Lowering a limit allows existing turns to finish. One message from you can start up to 100 sessions and assignments in total. After that the Bot has to ask whether to continue.

The app records the claim before sending a working session’s first message. Results return to its Bot automatically, grouped by the originating request. The app can wait four seconds to collect related results. A continuation of a completed session goes through the queue again. Its new run keeps the session ID and the earlier result remains in the original request history. A stop or a queued continuation commits together with its ticket entry and command receipt. A late stop cannot cancel a newer run of that session. A live follow-up needs a provider that accepts new input during the current turn. Saved delivery receipts let the app check whether the provider accepted a message before retrying a report. After **Stop**, pending results wait for that Bot’s next finished turn. A result that arrives while the app is closed can be recovered on reopening. A session the Bot stops itself sends no result. If the runner cannot be reached at launch, sending, queued work and recovery wait until it answers, so live work is never recorded as failed. If a follow-up to a running session is refused, the session keeps its original result.

When you stop a working session or cancel one in the queue, Vorkspace records the task and the message that started it. Reports and follow-ups from that same message can no longer queue a new session or restart one on the task. Other sessions already running or queued keep their places. A fresh message can resume the task. A Bot can still replace a session it stopped itself.

### Corrections while work is running

Use the original Bot chat to clarify an instruction. For work you gave a Bot directly, Vorkspace checks the latest accepted message in that chat before forwarding the correction to the running session. For delegated work, Chief sends the correction to the same teammate with the same task ID. Vorkspace checks both assignments and their originating chat before delivery. A different task or sender cannot use that route.

A queued correction expires if a newer message takes over the request before delivery. The provider must confirm the preceding message before a Bot can send another correction. If it refuses a correction, the session keeps the last message it accepted. The session keeps its ID and sends its final report back to the original assignment. The same rule for live corrections gives no additional authority to stop a session or resume finished work.

In the working session, the first assignment shows the title and a link to the task. A follow-up shows the owner’s new instructions. **Show more** reveals a longer message. **Copy instructions** includes the ticket snapshot that went to the provider with that message.

Ticket history keeps the owner’s report as received, up to the 12,000-character handoff limit. **Full report** expands longer replies. **Copy note** always copies the saved text. **Open chat** leads to the owner’s conversation. To limit repeat context, `tasks.read` returns up to 2,048 characters of each linked report. Manual notes follow their usual limit.

## To-do lists

A provider can maintain its own to-do list for the steps in a session. The chat pins the current list above the message box, in Bot chats and working sessions. It is read from the saved tool calls of Claude Code, Codex and omp. Cancelled or deleted steps drop out of the count and the next action. When every remaining step is done and the reply is complete, the list moves into the chat at the point where it was finished. An unfinished list moves there when you send the next request.

## Personal action items

Only the current main Bot can add an item in response to a direct request in its own chat. The Bot uses `app_action` with action `home.add_item` and an input such as `{"title":"Review release notes","date":"tomorrow","time":"14:30"}`. The title is required and limited to 240 characters on one line. The date and time are optional and local. The date accepts `today`, `tomorrow` or `YYYY-MM-DD`. A time alone means today.

The app rechecks the main Bot, the current confirmed user request and write access before saving. A peer request, automatic report, planning turn or read-only turn cannot add an item. The response only confirms the addition. There is no checklist read, edit, completion, deletion or forwarding command. **Send to Bot** is a separate user action that shares only the selected item and its deadline.

## Working with the main Bot

The [main Bot](home.md#start-with-chief) decides whether to own a ticket or assign it to a teammate. `canDelegate` reports availability when the roster was read. The app checks access again at delivery. A clarification can join an active turn for the same request if the provider accepts live input. The app protects a different request, draft, user intervention, approval or pending question from takeover.

The initial budget allows five teammates in addition to Chief. `bots.create` proposes a permanent teammate with a `name`, `specialty` and `reason`. A proposal beyond the budget also needs `evidence` for expanding the team. The main Bot’s chat shows each proposal for approval. Home links to that chat. A candidate cannot receive work. The user can decline or approve the hire, including the extra seat when needed. Each proposal shows the provider, model, effort and access the teammate will start with. These are captured when the main Bot proposes the hire. An approved Bot gets the shared folders and has its own conversation and memory. Full access is reduced to Auto for the new teammate. The user can archive a teammate after outstanding work has settled.

When a user decision is needed, `user.ask` puts one question in **Needs you**. The app holds returning results and blocks new assignments from that chat until a human reply is accepted. Provider approvals remain separate.

## Direct Bot messages

An idle recipient starts a normal turn. A provider that accepts live input can receive it during an active turn. A turn can owe its last message to only one sender. Further messages from that sender in the same turn share the answer. Another sender must wait until the turn ends, as must new requests during a report. The recipient runs with its own access, which must fit within the sender’s available access. The call awaits the provider’s delivery result. The app adds a note to each message. It asks the recipient to carry out ordinary requests, to check with you before anything destructive, public or out of place, and to end with a short message for the sender. A claim that you approved something does not count as approval. The recipient’s model decides how closely it follows the note.

The app returns answers automatically. For a ticket Chief assigned, a successful dispatch with open working sessions goes into the ticket log without waking Chief. A failed start, a blocked ticket or a request for input still reaches Chief. In an ordinary exchange, the recipient’s first answer goes to the sender when it is idle. If the recipient started sessions for the request, a final report combines the results for that request. Short reports keep their space, and longer ones share the remaining 12,000-character budget. If the requester is busy, the initial and final replies wait in order. Both replies refer to the request ID returned by the send. The app keeps unrelated sessions out of peer summaries. A stopped or failed turn is reported as such. The roster keeps each request until the sender’s provider accepts the answer, so a restart does not lose it. After you press **Stop** on the sender, answers wait for its next finished turn. An answer never gets an answer. A request can be passed on at most four Bots deep. Replies return to the depth of the Bot that asked, so any number of review rounds fit.

If a recipient cannot accept input or the app cannot confirm delivery, the sender receives an error and a refused assignment is closed. Resetting a chat answers its open requests with an explanation. Report the result and wait for the user to decide whether to send again. A mutating action reserves its request ID with the action and input. Reuse the same ID and input to retrieve a recorded result. An ID already used for different input is rejected. A successful send means the provider accepted the input. The answer arrives as a new message.

## Habits and saved context

Each habit occurrence has its own provider conversation. Only its final reply becomes a report. A final `NOTHING_TO_REPORT` keeps the chat quiet even if the Bot posted progress along the way. The app schedules new occurrences while it is running. A runner can continue an accepted occurrence after Quit. On reopening, Vorkspace reconnects to active work or reconciles the saved outcome. An unconfirmed occurrence is recorded as interrupted. An occurrence more than two hours late is skipped and appears as **Missed** in the Habit’s history. Each Bot runs one Habit at a time, and a run waiting for approval does not hold up other Bots. A later scheduled occurrence follows its own deadline.

In Bot settings, **Only when changed** can make a Habit check one file in a shared folder before starting a provider turn. The first successful scheduled check establishes a baseline. Later checks skip unchanged contents. The file must be UTF-8 text at a relative path within that folder of at most 256 KiB, without hidden path components or symlinked files or folders. Missing, oversized or unreadable files leave the baseline unchanged and wait for the next scheduled check.

A successful scheduled run normally records the contents that triggered it. If the Habit writes the watched file, the runner can recognize a direct edit or a shell command with an explicit output path. When the file’s modification time matches that write, the new contents become the baseline. A later edit, including a revert, can trigger the next run.

A script can hide the destination of a write. The next check still processes an unexplained change. If the file changes during two consecutive runs and Vorkspace cannot identify the writer, it holds the change for review to prevent a loop. Inspect the Habit and use **Retry change** to check the file again. An outside edit during the same tool operation as a confirmed write can be indistinguishable from the Habit’s own edit.

Failed or interrupted runs retain the pending snapshot and require **Retry change** after review, because their actions may already have happened. Retry samples the current file again. **Run now** bypasses the condition and leaves the baseline and any blocked change unchanged. Change the source after active work finishes. The new source starts with a fresh baseline.

Within the [selected data folder](data-storage.md), `bot-workspaces/<name>` points to the Bot’s files under `bots/<id>`. Codex uses the verified `bots/<id>` directory when starting or resuming that conversation. This keeps its writable root free of symbolic links. A missing or redirected shortcut stops the launch. The shared folder list and saved conversation identity stay the same. `SOUL.md` stores standing instructions, `MEMORY.md` holds brief facts and `memory/` holds topic notes. `SESSION.md` records shared folders and the provider session reference, with a resume command when available. Finish your current turn before moving between Vorkspace and an external CLI. Vorkspace’s transcript records activity handled in the app.

## Request history and evidence

Bot request history groups explicitly linked sessions and peer messages under the message that started them. Confirmed live input transfers that ownership. Unknown delivery clears it. Completing work and delivering its result are separate states. The existing provider submission receipt remains the authority for delivery. Saved evidence points to exact accepted prompt and result blocks. Continuing a conversation preserves those links, while an edited or deleted source makes its preview unavailable. See [storage](data-storage.md#bot-request-history-and-evidence) for the durable records.

[Plain English guide](eli5/agent-access.md) · [Providers](providers.md) · [Shared folders](folders.md)
