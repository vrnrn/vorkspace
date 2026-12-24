# Local hang diagnostics

When the app spends half a second or more on one piece of foreground work, it can save a small timing report on your Mac. If the app is still stuck after five seconds, a separate writer can leave a clue before the work finishes. When there is nothing to check, the writer sleeps.

For a standard installation, open `~/Library/Application Support/Vorkspace Local/format-10/diagnostics/hang-0.jsonl`. If you use a different [app database](data-storage.md), look for `diagnostics/` beside it. The folder appears after the first recorded incident. Up to two older files, `hang-1.jsonl` and `hang-2.jsonl`, contribute to the 3 MiB total limit.

The report names the kind of work and how long it took. It leaves out your messages, file contents, typed keys and pictures. Nothing is uploaded. A missing report can also mean that the app closed before the writer finished, or that the delay happened somewhere the recorder could not see.

[Technical guide](../hang-diagnostics.md)
