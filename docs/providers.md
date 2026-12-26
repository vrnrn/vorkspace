# Provider setup

Install and sign in to a supported local CLI. Select a project and model in Vorkspace, then send a message. **Settings → Providers** shows detected CLIs and lets you configure a binary path, choose a default model, and hide models from the picker. The available models and effort levels come from each provider.

| CLI | Sign-in |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/quickstart) | Run `claude auth login`, or use **Sign in** when a chat asks for it. |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | Run `codex login`, or use **Sign in** when a chat asks for it. |
| [omp](https://omp.sh/docs) | Configure your provider account in omp. |

## Sending a message

Click **Send** to start a turn or add a message to the active turn when the provider is ready. The CLI decides how to handle input during a turn. If startup, an approval, a question, or an outstanding delivery blocks a send, the draft stays in the composer for you to send when ready. **Stop** requests cancellation of the active turn.

`/plan` applies a planning instruction to a new turn. `/compact` asks the selected CLI to compact an idle session where supported. Manage skills and tools such as MCP servers in the provider CLI.

In omp, **Supervised** asks before writes and commands. **Read-only** and Plan restrict the available tools to reading and searching files. **Full access** selects omp’s automatic approval mode, subject to its own rules. Choosing omp from a chat using Auto or Auto-accept edits selects Supervised because omp offers different permissions.

Independent Bots can message each other through the app bridge. Vorkspace opens the recipient’s own chat as needed. A message can start a turn there or reach a ready CLI during a turn. Delivery failures go back to the sender. See [agent app access](agent-access.md).

The CLI owns conversation context, compaction and continuation. Vorkspace resumes the saved provider session. If the CLI explicitly reports that it no longer exists, the next Send starts a new session in the same conversation. Connection and sign-in errors preserve the binding. A provider change starts a fresh native session with a short, local recap on the next ordinary message. The recap can include excerpts from the last two prompts, the last answer and edited file paths. It stays local until the next ordinary message to the destination provider. Choose **Omit recap** before sending to leave that context out. A failed launch leaves the previous session available when switching back if the handoff is still pending.

Quitting Vorkspace leaves accepted turns with a local runner. Reopen to see the result, answer a pending request or use Stop. Bot actions that use Vorkspace itself, including peer messages, need the app running and connected. Hiding the main window leaves the app running. If the runner itself dies, check any unconfirmed input before sending another copy.

For user-directed sharing, **Handoff** opens a new chat with another provider and includes a brief recap when you send your next instruction.

## Commands and skills

Type `/` at the start of a message in a project chat or a Bot chat. Filter by name, alias or description. Use the arrow keys and **Tab** or click a row. **Enter** accepts an exact command or a row you navigated to. Otherwise it submits the text as written. **Esc** closes suggestions without changing the draft.

- **Codex** lists enabled skills for the chat’s working directory through `skills/list`. Type `$` at a word boundary in a message or choose `/skills`. A selection inserts `$name` and includes the path returned by Codex when the turn starts. Send a selected skill after the current reply so Codex loads its instructions. Removing the mention, switching providers or reloading the draft discards the path. Manually typed and restored `$name` text goes to Codex as written.
- **Codex shortcuts** include `/model` and `/permissions`, which open Vorkspace menus. In a project chat, `/mention` opens the file picker and `/review` starts an inline Codex review of uncommitted changes. Text after `/review` becomes custom review instructions. Reviews use `review/start`, run in their own turn, and accept no Plan mode, attachments or selected skills. A pending handoff waits for the next regular message. If there is also a skill called `review`, use `$review` for that skill.
- **Claude Code** advertises commands and skills during initialization and can update the list when a session starts. Bot discovery includes the same assigned projects as a turn. A selected `/name` stays at the front of the message. Claude interprets arguments such as `@file`. Attached files and images go in separate user content blocks before the command. If a Claude command has the same name as a local action, use `/claude:plan` or `/claude:compact`. Bot commands get the app manual separately. A pending provider recap waits for the next ordinary message.
- **omp** continues to use the commands advertised by its RPC connection. `/omp:plan` and `/omp:compact` select provider commands with those names.

A focused picker loads the provider list in the background without sending a prompt or resuming a chat. A chat reuses recent results for 30 seconds. A provider switch clears the list. The CLI determines which commands and skills are available in a given directory. Terminal interface controls may be absent. Project chats also complete `@` file mentions. Bot chats leave `@` text alone.

## Sign-in and limits

Each provider uses the same signed-in identity across projects. The CLI owns its account and credentials. When a turn fails because the CLI is signed out, the chat offers **Sign in**, which starts the CLI’s own browser sign-in.

When a CLI reports a rate limit, the conversation shows the reset time if supplied. If the refused prompt is in the composer, use **Send** to try it again. When the composer is empty and the provider session is still available, **Retry now** asks the agent to continue. Vorkspace does not schedule a retry.

A finished turn releases its provider process. The next turn starts a fresh process and can resume the same native conversation. Bot permissions are scoped to the active turn.

## CLI updates

By default, Vorkspace checks its selected installations of Claude Code, Codex, and omp at launch and uses their existing install methods. It skips hidden providers and leaves an installation alone while Vorkspace is using it for a turn or sign-in. For native Claude Code, Vorkspace waits until Claude’s stable release is newer before asking Claude Code to update through its configured release channel. The update notice appears after the selected CLI reports a newer version. For an omp package installed under the default Bun directory, Vorkspace keeps the launcher and matching native packages on the same version. Stable-only installers leave prereleases to their original update channel.

Turn off **Automatically update CLIs** in **Settings → Providers** to review updates before installing them. **Settings → General → Check CLI updates** checks on demand and reports available updates, copies Vorkspace cannot update, and checks it could not complete. For a copy managed by another application, use that application’s updater.

[Plain English guide](eli5/providers.md) · [Storage](data-storage.md) · [Build locally](building.md)
