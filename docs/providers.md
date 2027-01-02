# Provider setup

Install and sign in to a supported local CLI. Choose a model and send a message. Share working folders with the team from **Settings → Filesystem**. **Settings → Providers** shows detected CLIs and lets you configure a binary path, choose a default model, and hide models from the picker. The available models and effort levels come from each provider. [Setup](setup.md#how-clis-are-checked) also checks whether each CLI reports that it is signed in.

| CLI | Sign-in |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/quickstart) | Run `claude auth login`, or use **Sign in** when a chat asks for it. |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | Run `codex login`, or use **Sign in** when a chat asks for it. |
| [omp](https://omp.sh/docs) | Configure your provider account in omp. |

## Sending a message

Click **Send** to start a turn or add a message to the active turn when the provider is ready. The message that starts a turn appears in the chat at once, while the CLI starts. If the CLI never accepts it, it returns to the composer ahead of anything typed since. The CLI decides how to handle input during a turn. If startup, an approval, a question, or an outstanding delivery blocks a send, the draft stays in the composer for you to send when ready. **Stop** requests cancellation of the active turn.

`/plan` applies a planning instruction to a new turn. `/compact` asks the selected CLI to compact an idle session where supported. Configure tools such as MCP servers and general skill availability in the provider CLI.

In omp, **Supervised** asks before writes and commands. **Read-only** and Plan restrict the available tools to reading and searching files. **Full access** selects omp’s automatic approval mode, subject to its own rules. Choosing omp from a chat using Auto or Auto-accept edits selects Supervised because omp offers different permissions.

Independent Bots can message each other through the app bridge. Vorkspace opens the recipient’s own chat as needed. A message can start a turn there or reach a ready CLI during a turn. Delivery failures go back to the sender. See [agent app access](agent-access.md).

The CLI owns conversation context, compaction and continuation. Vorkspace resumes the saved provider session. If the CLI explicitly reports that it no longer exists, the next Send starts a new session in the same conversation. Connection and sign-in errors preserve the binding. A provider change starts a fresh native session with a short, local recap on the next ordinary message. The recap can include excerpts from the last two prompts, the last answer and edited file paths. It stays local until the next ordinary message to the destination provider. Choose **Omit recap** before sending to leave that context out. A failed launch leaves the previous session available when switching back if the handoff is still pending.

Quitting Vorkspace leaves accepted turns with a local runner. Reopen to see the result, answer a pending request or use Stop. Bot actions that use Vorkspace itself, including peer messages, need the app running and connected. Hiding the main window leaves the app running. Vorkspace quietly reconnects when the runner is temporarily unavailable. Sending waits until Vorkspace knows which conversations are active. If the runner itself dies, check any unconfirmed input before sending another copy.

For user-directed sharing, **Handoff** opens a new chat with another provider and includes a brief recap when you send your next instruction.

After a direct message to Claude Code, an empty composer can show the CLI’s [next prompt suggestion](https://code.claude.com/docs/en/interactive-mode#prompt-suggestions) in dim text. **Tab** or **Right Arrow** inserts it as an editable draft. Typing or **Esc** dismisses it. Claude can skip suggestions and counts the background request toward your usage. Vorkspace uses the existing stream and skips suggestions for automated work.

## Commands and skills

Type `/` at the start of a message in a standalone chat or a Bot chat. Filter by name, alias or description. Use the arrow keys and **Tab** or click a row. **Enter** accepts an exact command or a row you navigated to. Otherwise it submits the text as written. **Esc** closes suggestions without changing the draft.

- **Codex** lists enabled skills for the chat’s working directory through `skills/list`. Type `$` at a word boundary in a message or choose `/skills`. A selection inserts `$name` and includes the path returned by Codex when the turn starts. Send a selected skill after the current reply so Codex loads its instructions. Removing the mention, switching providers or reloading the draft discards the path. Manually typed and restored `$name` text goes to Codex as written.
- **Codex shortcuts** include `/model` and `/permissions`, which open Vorkspace menus. In a standalone chat, `/mention` opens the file picker and `/review` starts an inline Codex review of uncommitted changes. Text after `/review` becomes custom review instructions. Reviews use `review/start`, run in their own turn, and accept no Plan mode, attachments or selected skills. A pending handoff waits for the next regular message. If there is also a skill called `review`, use `$review` for that skill.
- **Claude Code** advertises commands and skills during initialization and can update the list when a session starts. Bot discovery includes the same shared folders as a turn. A selected `/name` stays at the front of the message. Claude interprets arguments such as `@file`. Attached files and images go in separate user content blocks before the command. If a Claude command has the same name as a local action, use `/claude:plan` or `/claude:compact`. Bot commands get the app manual separately. A pending provider recap waits for the next ordinary message.
- **omp** continues to use the commands advertised by its RPC connection. `/omp:plan` and `/omp:compact` select provider commands with those names.

A focused picker loads the provider list in the background without sending a prompt or resuming a chat. A chat reuses recent results for 30 seconds. A provider switch clears the list. The CLI determines which commands and skills are available in a given directory. Terminal interface controls may be absent. Standalone chats also complete `@` file mentions. Bot chats leave `@` text alone.

## Building with Chief

An [ordinary request to Chief](home.md#start-with-chief) uses the conversation’s own provider and permissions. A new specialist receives a separate conversation and starts with planning turned off. Existing Bots keep their own settings. Normal builds can edit files and run tests within those settings.

When Codex reports version 0.180 or later, Vorkspace sends app instructions and background material in `additionalContext` for new turns and live input. The visible prompt carries the user’s message or the teammate’s request. File contents, reports and technical notes stay separate from app instructions. Older CLIs receive the combined context in the prompt. The native Bot tools for teammates, questions, epics, tasks and sessions use the same [app permissions](agent-access.md#app-permissions) as their CLI equivalents. Static instructions tell the primary Bot to coordinate in chat and dispatch hands-on work to provider sessions. A working session receives its brief and a snapshot of its ticket’s title, description, criteria and revision. The ticket and brief stay outside trusted instructions. Working sessions have no access to Bot controls.

## Plan and read-only turns

Explicit Plan turns ask Codex to wait for decisions. Vorkspace displays the completed plan as a chat message, separate from the progress checklist. Blocking requests wait for an answer or a skip. An optional question can remain visible while the Bot continues. When Codex finishes normally, any open optional questions missing from the transcript are saved as text. Reply with a new message. Codex MCP confirmation forms are declined on read-only and Plan turns. Ordinary supervised conversations still ask for a decision.

## Sign-in and limits

Each provider uses the same signed-in identity across shared folders. The CLI owns its account and credentials. When a turn fails because the CLI is signed out, the chat offers **Sign in**, which starts the CLI’s own browser sign-in. Vorkspace discards the sign-in command’s output. A successful sign-in clears the prompt for that provider without sending your draft.

If a provider disconnects, unfinished tools retain any output already received. A short status marks an interrupted reply or compaction. Vorkspace keeps provider diagnostics out of these status messages and the delivery reports passed between Bots. When a reason is available, **Details** shows up to 600 characters on request. With **Details** open, the arrow keys and Page Up or Page Down scroll the text. Home and End jump to the first and last lines. It closes when you leave the chat, change the draft or receive a new turn result.

When a CLI reports a rate limit, the conversation shows the reset time if supplied. If the refused prompt is in the composer, use **Send** to try it again. When the composer is empty and the provider session is still available, **Retry now** asks the agent to continue. Vorkspace never resends your own message. Results and replies from other Bots wait during the limit and are delivered once the reset time passes or you dismiss the notice.

A finished turn releases its provider process. The next turn starts a fresh process and can resume the same native conversation. Bot permissions are scoped to the active turn.

## CLI updates

By default, Vorkspace checks its selected installations of Claude Code, Codex, and omp at launch and uses their existing install methods. It skips hidden providers and leaves an installation alone while Vorkspace is using it for a turn or sign-in. For native Claude Code, Vorkspace waits until Claude’s stable release is newer before asking Claude Code to update through its configured release channel. The update notice appears after the selected CLI reports a newer version. For an omp package installed under the default Bun directory, Vorkspace keeps the launcher and matching native packages on the same version. Stable-only installers leave prereleases to their original update channel.

Turn off **Automatically update CLIs** in **Settings → Providers** to review updates before installing them. **Settings → General → Check CLI updates** checks on demand and reports available updates, copies Vorkspace cannot update, and checks it could not complete. For a copy managed by another application, use that application’s updater.

[Plain English guide](eli5/providers.md) · [Storage](data-storage.md) · [Build locally](building.md)
