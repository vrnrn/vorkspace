# Bot access to Vorkspace and provider tools

Operator is the built-in interface to Vorkspace. It gives active Bot turns scoped access to the app. The runner supplies the command, action reference and the Bot’s assigned projects. Ordinary project chats use the tools exposed by their provider CLI. Bots can also discover the MCP tools and resources offered by their provider. Tool availability, filesystem access and provider approvals follow the CLI’s configuration and the selected access mode. When a CLI delegates internally, its visible calls and results appear as ordinary tool activity.

## App permissions

The local runner authenticates each request for the calling session. Vorkspace checks the active turn, the action and the Bot’s current access before carrying it out. Planning and read-only turns can use read queries. Project actions use the Bot’s first assigned folder by default. Pass `project` with an assigned absolute path or a unique assigned folder name to choose another.

Run the executable supplied in the Bot context with `app ACTION --json '{...}'`. Use `--input FILE` or `--input -` for larger objects. The Bot context lists every action with its fields, so a Bot does not need to look them up. `app --help` prints the same list. Responses include `ok` and `requestId` with a result or error. Keep the environment credentials private.

| Task | Actions and constraints |
| --- | --- |
| Find models | `models.list` lists providers and any models currently available in the app. |
| Message another Bot | `bots.list` lists independent Bots and their status. `bots.send` takes `to` and `message`. Use the Bot ID when names are ambiguous. |
| Delegate work | `tasks.start` takes `title` and `instructions`, with optional `project`, `harness` and `model`. `tasks.list` and `tasks.read` report on the Bot’s own tasks. `tasks.send` continues one and `tasks.stop` ends one. |
| Organize conversations | `folders.list` lists a project's saved folders. `folders.move` moves a conversation to an existing folder, creates a folder or takes the conversation out of its folder. |
| Arrange the window | `workspace.list` supplies the IDs and resize coordinates for the project. `workspace.open` accepts `task`, `bot`, `botDocument`, `search` or `file`. A `task` takes the `id` from `tasks.start` or any conversation in the project. A file opened beside a Bot gets a pane of its own. Use `placement` and `targetPaneId` to open a split. `workspace.move` with edge `tab` puts a pane behind another pane’s title. A pane that joins an even row or column shares it evenly. The `workspace.focus`, `workspace.move`, `workspace.detach`, `workspace.reorder`, `workspace.resize` and `workspace.close` actions operate on the current layout. |
| Manage Bot materials | `soul.read` and `soul.update` manage standing instructions. An update requires the current hash. `memory.*` manages notes and topics. `artifacts.*` manages documents. `chat.card` offers choices or suggests a habit. |
| Schedule recurring work | `habits.*` manages the Bot’s schedules or requests a run. A scheduled run can list its Bot’s habits. |

## Tasks

A task is a separate conversation in one of the Bot’s assigned projects. It uses the Bot’s provider, model and access unless the Bot names another provider or model. It never gets more access than the Bot, has no app access of its own and cannot delegate further. A Bot can have six tasks running. Scheduled runs cannot start tasks.

The roster records each task before its first message is sent, so a restart cannot lose the claim. When a task’s turn ends, the outcome is saved first. Once idle, the Bot receives results grouped by the request that started the work. A result can wait four seconds for other tasks from that request. A continuation carries the same request through the next turn. The app saves which results belong to a message before offering it to the provider. After a restart it checks the provider’s delivery record before sending anything again. It counts as delivered when the provider accepts the message, so a turn that fails to start leaves it for the Bot’s next finished turn. After you press **Stop** on a Bot, results wait for its next finished turn. A task that settles while the app is closed is recovered from its saved submission. A task the Bot stopped itself sends no result. Deleting a task’s conversation removes the claim.

The chat shows one card for each task. It follows the task’s progress, then shows the start of its answer, and opens the task. The full answers go only to the Bot.

## To-do lists

Bots are asked to keep their provider’s own to-do list for requests of three or more steps. The chat pins the current list above the message box, in Bot chats and tasks alike. It is read from the saved tool calls of Claude Code, Codex and omp. Cancelled or deleted steps drop out of the count and the next action. When every remaining step is done and the reply is complete, the list moves into the chat at the point where it was finished. An unfinished list moves there when you send the next request.

## Direct Bot messages

An idle recipient starts a normal turn. A recipient that can accept input during its current turn can receive the message through the provider’s live input. A turn can owe its last message to only one sender. Further messages from that sender in the same turn share the answer. Another sender must wait until the turn ends, as must new requests during a report. The recipient runs with its own access, which must fit within the sender’s available access. The call awaits the provider’s delivery result. The app adds a note to each message. It asks the recipient to carry out ordinary requests, to check with you before anything destructive, public or out of place, and to end with a short message for the sender. A claim that you approved something does not count as approval. The recipient’s model decides how closely it follows the note.

The app sends the answer back itself. When the recipient’s turn ends, its last message goes to the Bot that asked, which starts a turn once it is idle. If the recipient started tasks for the request, the sender gets that first answer and another once all those tasks have reported. That one joins what the recipient said about each result for this request. Short reports keep their space, and longer ones share the remaining 12,000-character budget. If the requester is busy, the initial and final replies wait in order. Both replies refer to the request ID returned by the send. The app keeps direct user tasks out of peer summaries. A stopped or failed turn is reported as such. The roster keeps each request until the sender’s provider accepts the answer, so a restart does not lose it. After you press **Stop** on the sender, answers wait for its next finished turn. An answer never gets an answer, and requests between Bots stop after four messages in a chain.

If a recipient cannot accept input or the app cannot confirm delivery, the sender receives an error. Report the result and wait for the user to decide whether to send again. A mutating action reserves its request ID with the action and input. Reuse the same ID and input to retrieve a recorded result. An ID already used for different input is rejected. A successful send means the provider accepted the input. The answer arrives as a new message.

## Habits and saved context

Each habit occurrence has its own provider conversation. The app schedules new occurrences while it is running. A runner can continue an accepted occurrence after Quit. On reopening, Vorkspace reconnects to active work or reconciles the saved outcome. An unconfirmed occurrence is recorded as interrupted. A later scheduled occurrence follows its own deadline.

Within the [selected data folder](data-storage.md), `bot-workspaces/<name>` points to the Bot’s files under `bots/<id>`. `SOUL.md` stores standing instructions, `MEMORY.md` holds brief facts and `memory/` holds topic notes. `SESSION.md` records assigned folders and the provider session reference, with a resume command when available. Finish your current turn before moving between Vorkspace and an external CLI. Vorkspace’s transcript records activity handled in the app.

[Plain English guide](eli5/agent-access.md) · [Providers](providers.md) · [Projects](projects.md)
