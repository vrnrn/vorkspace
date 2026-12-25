# Data selection and storage

## Data folder

| Launch | Database |
| --- | --- |
| Desktop, `npm run dev`, or `--vorkspace-data` | `~/Library/Application Support/Vorkspace Local/format-10/vorkspace.db` |
| `npm run dev -- --dev-data` | `~/Library/Application Support/Vorkspace Local Development/format-10/vorkspace.db` |
| `VORKSPACE_DEV_DATA_DIR=/absolute/path npm run dev -- --dev-data` | `/absolute/path/vorkspace.db` |
| `npm run dev -- --vorkspace-db /absolute/path/store.db` | The named database and its containing folder |

The default desktop and development locations each use the current storage format number. Changing that number starts an empty store in its own folder and leaves previous files in place. Ordinary builds with the same format reuse the store. Explicit paths always select exactly the supplied location.

Use a dedicated empty folder when creating a store. The app serializes first creation and prepares the SQLite schema in a private temporary file before publishing it without overwriting an existing database. Existing stores must have the current format marker and required schema. Vorkspace leaves earlier installations untouched. If an explicitly selected store is incompatible, choose a fresh folder.

The sample flags `--fixture`, `--chat-fixture` and `--visual-fixture` require development data. Add `--check-data` to open an existing store read-only, check SQLite consistency and foreign keys, and print its session count.

## Where data lives

| Data | Owner |
| --- | --- |
| Workspace layout, preferences, projects, conversation folders and Bot roster with its task records | SQLite in the selected data folder. |
| Bot documents | SQLite stores reports by Bot and document ID, separately from the roster. Listings use metadata. The visible reader and `artifacts.read` load one body and its labels in a single query. When the window appears or gains focus the app checks SQLite for external commits before refreshing its catalog. |
| Bot cards | A document write commits its command result and card together. Once the primary chat is idle, one transaction appends its pending cards and clears the corresponding payloads. The saved command result remains available for exact retries. A Habit keeps its own cards for report recovery. The transcript retains each original card. Visible cards get the current document title and format from the catalog and the current Habit status from the Bot’s schedule. Refreshing those labels never edits history. |
| Conversation display history and provider binding | SQLite stores the provider and model selection, the native session reference and the transcript recorded in Vorkspace. Transcript blocks have indexed positions and revision checks. |
| Native conversation context, history and credentials | The provider CLI keeps these in its own configuration and storage. Development data uses the same CLI sign-ins as the desktop. Project files stay in their original folders. |
| Bot files | `bots/<id>/` holds `SOUL.md`, `MEMORY.md`, topic notes and `habits.json`. A named entry in `bot-workspaces/` points to the same files. `SESSION.md` records the provider reference and resume command when available. |
| Images | Pasted images are private files in `composer-attachments/`. An imported chat background lives in `backgrounds/`. |

## Drafts, delivery and Habits

Vorkspace tries to save the latest draft text, selection and attachments for each conversation. Send does not wait for autosave. The runner records a submission before writing to a CLI. A reserved or in-flight message stays out of draft restoration. An explicit refusal makes that draft available again if no newer typing has replaced it. The message ID keeps acceptance of an earlier message from clearing the new one.

A durable acceptance distinguishes an interrupted turn from an input whose delivery remains uncertain. Reopening after a runner crash can recover an undelivered reservation, show an unconfirmed dispatch or show an interruption after acceptance. Vorkspace never replays these messages automatically.

Streaming text appears from memory. During continuous output, the runner normally saves the changed portion about every three seconds. Each save has a fixed cost on disk, so saving more often mostly adds writes. Requests for input and final results trigger a save immediately. Quitting the interface leaves this work in the runner. If the runner or Mac fails, the latest unsaved output can be missing from local history.

A detached local runner owns provider processes and saves accepted work independently of the window. Reopening attaches to active work or reads the saved transcript. A direct Bot message uses the receiving Bot’s ordinary or live-input send path. Failure or uncertainty goes back to the sender.

The app schedules Habits while it is open. Each occurrence uses its own provider conversation. A claim in `habits.json` links to the SQLite submission so the app can recover its outcome. A report is saved once in the Bot’s chat under that occurrence’s identity before the claim is cleared. Recovery never relaunches the occurrence.

## Maintenance

If a turn save conflicts with the recorded transcript, the store preserves the committed history. It records structural details of the refusal in `diagnostics/history-refusals.jsonl`.

A bounded startup pass collects old, unreferenced composer images. Collection defers when another live owner is using the cache, the scan cannot finish, or the database changes during the check.

[Plain English guide](eli5/data-storage.md) · [Architecture](architecture.md)
