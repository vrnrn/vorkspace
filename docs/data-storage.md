# Data selection and storage

## Data folder

| Launch | Database |
| --- | --- |
| Desktop, `npm run dev`, or `--vorkspace-data` | `~/Library/Application Support/Vorkspace Local/format-10/vorkspace.db` |
| `npm run dev -- --dev-data` | `~/Library/Application Support/Vorkspace Local Development/format-10/vorkspace.db` |
| `VORKSPACE_DEV_DATA_DIR=/absolute/path npm run dev -- --dev-data` | `/absolute/path/vorkspace.db` |
| `npm run dev -- --vorkspace-db /absolute/path/store.db` | The named database and its containing folder |

The default locations stay the same across builds. The folder name `format-10` is just a name. Explicit paths always select exactly the supplied location.

Use a dedicated empty folder when creating a store. The app serializes first creation and prepares the SQLite schema in a private temporary file before publishing it without overwriting an existing database. An existing file must be a Vorkspace database with the expected tables. Anything else is refused and left unchanged.

The sample flags `--fixture`, `--chat-fixture` and `--visual-fixture` require development data. Add `--check-data` to open an existing store read-only, check SQLite consistency and foreign keys, and print its session count.

## Where data lives

| Data | Owner |
| --- | --- |
| Workspace layout, preferences, shared folders, conversation groups and Bot roster | SQLite in the selected data folder. |
| Main Bot and decisions | First launch saves the new roster and `workspace.main_bot` together. A saved empty roster or a cleared selection survives restart. Each specialist keeps its specialty and creator ID in the roster. A question lives at `bot-question:<session>`. New questions record the last reserved submission at `bot-question-after:<session>`. Only a later accepted human message in the same chat resolves it. `ticket-question/<session>` identifies the affected task. Removing a chat closes the question without an answer and expires that chat’s pending hires. |
| Teams | The first team is the workspace’s own: its folders are the roster’s `filesystem` and its lead is `workspace.main_bot`. The roster’s `teams` holds the ID, name, lead, folders, session limit and default model of each other team. A Bot, task or epic names its team by ID, and one without an ID belongs to the first team. |
| Shared access | The roster’s `filesystem` field stores the first team’s shared folder list. An empty list shares nothing. Bots receive the list when the roster loads and never store a copy. Opening old chats, restoring tabs or changing Explorer selection cannot grant folder access. |
| Setup | `setup` in the workspace settings holds the current screen of an unfinished [setup](setup.md). The first launch saves it together with Chief. Finishing or skipping removes it last. `setup_skipped` stays after skipping, until setup is finished. |
| Home | The optional name lives in workspace preferences as `profile_name`. Bot turns receive it from there and never store a copy. The personal checklist lives in `home/action-items`. A write transaction checks that the saved item still matches what the user saw. For a main Bot addition, the new item and the command receipt commit together. |
| Analytics | Saved prompt blocks contain turn `metrics` and, when reported, `billing` token counts. In-memory daily totals reuse unchanged session revisions. The validated GitHub price file and check times use `analytics/model-pricing`, `analytics/pricing-checked` and `analytics/pricing-updated`. The bundled fallback is [pricing/models.json](../pricing/models.json). |
| Tasks and epics | SQLite settings rows under `work/ticket/` and `work/epic/` store individual records. Monotonic counters allocate IDs. A task stores its current owner, status, optional epic, criteria, dependencies, linked sessions, artifacts and dated activity. Revisions protect in-progress human edits. Log entries do not count as edits. |
| Working sessions | The roster retains the ticket ID, request identity, session ID and any queued instructions. A database writer takes each queued prompt once. The settings row `execution-limits` controls simultaneous work. The ticket log survives removal of a session. An accepted queued continuation or stop changes the session, ticket log and corresponding command receipt in one transaction. |
| Team decisions | Separate settings records keep the team budget, pending proposals, decisions and archived Bot snapshots. Restoring a teammate preserves the Bot ID and history, with the workspace’s current shared folders. |
| Bot documents | SQLite stores reports by Bot and document ID, separately from the roster. Listings use metadata. The visible reader and `artifacts.read` load one body and its labels in a single query. When the window appears or gains focus the app checks SQLite for external commits before refreshing its catalog. |
| Bot cards | A document write commits its command result and card together. Once the primary chat is idle, one transaction appends its pending cards and clears the corresponding payloads. The saved command result remains available for exact retries. A Habit keeps its own cards for report recovery. The transcript retains each original card. Visible cards get the current document title and format from the catalog and the current Habit status from the Bot’s schedule. Refreshing those labels never edits history. |
| Conversation display history and provider binding | SQLite stores the provider and model selection, the native session reference and the transcript recorded in Vorkspace. Transcript blocks have indexed positions and revision checks. |
| Bot request history and evidence | SQLite stores a derived index of explicit request links, bounded working session and peer metadata, and exact source locators. Existing local submissions remain the delivery authority. |
| Native conversation context, history and credentials | The provider CLI keeps these in its own configuration and storage. Development data uses the same CLI sign-ins as the desktop. Files stay in their original folders. |
| Bot files | `bots/<id>/` holds `SOUL.md`, `MEMORY.md`, topic notes and `habits.json`. A named entry in `bot-workspaces/` points to the same files. `SESSION.md` records the provider reference and resume command when available. |
| Images | Pasted images are private files in `composer-attachments/`. |

## Drafts, delivery and Habits

Vorkspace tries to save the latest draft text, selection and attachments for each conversation. Send does not wait for autosave. The runner records a submission before writing to a CLI. A reserved or in-flight message stays out of draft restoration. An explicit refusal makes that draft available again. If you typed something newer in the open window, the refused message is placed before it. The message ID keeps acceptance of an earlier message from clearing the new one.

A durable acceptance distinguishes an interrupted turn from an input whose delivery remains uncertain. Reopening after a runner crash can recover an undelivered reservation, show an unconfirmed dispatch or show an interruption after acceptance. Vorkspace never replays these messages automatically.

Streaming text appears from memory. During continuous output, the runner normally saves the changed portion about every three seconds. Each save has a fixed cost on disk, so saving more often mostly adds writes. Requests for input and final results trigger a save immediately. Quitting the interface leaves this work in the runner. If the runner or Mac fails, the latest unsaved output can be missing from local history.

A detached local runner owns provider processes and saves accepted work independently of the window. Reopening attaches to active work or reads the saved transcript. A direct Bot message uses the receiving Bot’s ordinary or live-input send path. Failure or uncertainty goes back to the sender.

The app schedules Habits while it is open. Each occurrence uses its own provider conversation. A claim in `habits.json` links to the SQLite submission so the app can recover its outcome. A report is saved once in the Bot’s chat under that occurrence’s identity before the claim is cleared. Recovery never relaunches the occurrence.

An optional file condition keeps hashes and observation metadata in `habits.json`, without copying the file’s contents. Its baseline, pending snapshot and in-flight snapshot survive restart. A successful scheduled run advances the baseline to the input or to the last confirmed output from that run. The runner saves a recognized output’s hash, size and observation time with the internal turn. Recovery uses that record so an edit made while the app was closed stays eligible. Two consecutive runs with unexplained changes to the watched file leave the latest change pending for review. Failure or interruption blocks automatic retries until the person reviews the occurrence. File check errors keep the baseline and use the next scheduled check. Manual runs leave these cursors unchanged.

## Work history and delivery

A working session, its initial queue entry, ticket log, command receipt and card commit in one transaction. The owner can continue that same session or open another. Status updates from execution record progress without closing the ticket. An assignment to a new owner keeps earlier sessions and their original authors. Archiving an owner transfers open tickets to the main Bot.

A linked question stores the task ID at `ticket-question/<session>`. The original chat keeps the answer. The work log records that the user replied. An accepted human reply resumes a waiting task if its dependencies are complete. A task that was in review returns to review. Unfinished dependencies or closing the source chat without an answer leave the task blocked. Manual status edits are preserved.

## Bot request history and evidence

The app saves a hiring proposal or a question in the same transaction as its command result. The user’s approval creates the teammate. Home links to the source conversation without making a second form. The main Bot’s assignments keep the original user message ID and the Bot that owes a reply. Accepted follow-ups during the same assignment reuse that reply. Opening a teammate’s chat or restarting the app leaves the delivery state intact. Drafts, automatic reports and failed sends leave a pending question intact.

The request index is projected when the roster changes and keeps earlier session attempts after continuation. It does not infer request ownership from nearby messages. Indexed ordering supports bounded pages without sorting the entire request archive. The index stores compact metadata rather than copied transcripts. Result delivery is recomputed from the existing submission receipt, so an accepted delivery can appear before the roster acknowledges it.

Accepted prompts record their exact source block. Completed working sessions and peer turns capture result locators at durable settlement. Result previews verify the saved block’s fingerprint and limit the returned text. A later continuation keeps the original source, while editing or deleting that block invalidates its preview. Unproven, internal or unavailable prompt sources do not become guessed evidence. Deleting a source or worker conversation, or removing its Bot, prunes the corresponding derived history.

## Maintenance

If a turn save conflicts with the recorded transcript, the store preserves the committed history. It records structural details of the refusal in `diagnostics/history-refusals.jsonl`.

A bounded startup pass collects old, unreferenced composer images. Collection defers when another live owner is using the cache, the scan cannot finish, or the database changes during the check.

[Plain English guide](eli5/data-storage.md) · [Architecture](architecture.md)
