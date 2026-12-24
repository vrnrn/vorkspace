# Local foreground hang diagnostics

The desktop installs a VorkUI foreground observer before opening the main window. It records long synchronous work on the app thread. CLI-only commands, including `--check-data`, skip the observer. Collection stays local.

## Reading a record

The log contains one JSON object per line. Times ending in `_ms` use milliseconds. Each record includes the app version, process ID, run start and observation time.

- An outer foreground callback that lasts at least 500 ms produces a completed record with `start_ms`, `stall_ms`, and `phase`. Callbacks that begin after the first presentation use the `steady` phase. `during_active_use` indicates a key press, mouse press, wheel event, or pinch during the callback or in the preceding 60 seconds.
- Completed records list up to eight of the longest spans lasting at least 1 ms, with relative start, duration, and nesting depth. Spans can overlap, so adding their durations can double-count work. `event_count` counts all measured spans and `contributors_elided` counts those omitted.
- The writer shares one deadline across a burst of activity and checks the current callback’s start time at that deadline. It can write one `active_task` record when the current outer callback has run for five seconds. The same call can also produce a completed record if it returns. Once the thread is idle and the deadline passes, the writer waits for a new message.

The observer sees typed categories, fixed action and view names, input kinds and task source locations. File names are shortened to workspace-relative paths or basenames, labels are bounded to 160 UTF-8 bytes and the record limit is 32 KiB. The observer receives no prompts, document text, keys typed, pointer coordinates, tool arguments or screenshots.

These intervals cover instrumented foreground work. They cannot identify the cause of a GPU stall, a blocked background task, a slow provider or a delay outside those callbacks. An active record is a point-in-time observation. Missing records alone do not establish responsiveness.

## Location and retention

The writer creates `diagnostics/` beside the [selected database](data-storage.md) on the first incident. For the standard desktop, open `~/Library/Application Support/Vorkspace Local/format-10/diagnostics/hang-0.jsonl`. Development data and `--vorkspace-db` use the directory containing their own database.

`hang-0.jsonl` is current, followed by `hang-1.jsonl` and `hang-2.jsonl`. Rotation keeps each file within 1 MiB including newlines. An incomplete final line is archived before further appends. Readers should skip malformed lines. An exclusive `hang.lock` and file identity checks guard the reserved names. Unsafe paths, oversized existing files or a write failure disable logging for the run.

A bounded channel holds eight messages. A full channel can lose incidents. `incidents_dropped` on the next completed record counts earlier failed deliveries of completed work. Only the writer encodes, writes, synchronizes and rotates logs. Shutdown allows up to 200 ms for the writer to drain. A forced exit can lose pending work.

## Checks

This command exercises the timing and storage rules with synthetic intervals and temporary directories.

```sh
cargo nextest run --locked --cargo-profile verify -p vorkspace-macos -E 'test(hang_diagnostics::)'
npm run target:prune
```
