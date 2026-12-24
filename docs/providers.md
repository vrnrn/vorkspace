# Provider setup

Install and sign in to a supported local CLI. Select a project and model in Vorkspace, then send a message. **Settings → Providers** shows detected CLIs and lets you configure a binary path, choose a default model, and hide models from the picker. The available models and effort levels come from each provider.

| CLI | Sign-in |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/quickstart) | Run `claude auth login` or use **Sign in** in Settings. |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | Run `codex login` or use **Sign in** in Settings. |
| [omp](https://omp.sh/docs) | Configure your provider account in omp. |

## Sending a message

Click **Send** to start a turn or add a message to the active turn when the provider is ready. The CLI decides how to handle input during a turn. If startup, an approval, a question, or an outstanding delivery blocks a send, the draft stays in the composer for you to send when ready. **Stop** requests cancellation of the active turn.

`/plan` applies a planning instruction to a new turn. `/compact` asks the selected CLI to compact an idle session where supported. Configure provider tools, including MCP servers, through the CLI or its configuration. Vorkspace discovers skills for preview and use.

In omp, **Supervised** asks before writes and commands. **Read-only** and Plan restrict the available tools to reading and searching files. **Full access** selects omp’s automatic approval mode, subject to its own rules. Choosing omp from a chat using Auto or Auto-accept edits selects Supervised because omp offers different permissions.

Independent Bots can message each other through the app bridge. Vorkspace opens the recipient’s own chat as needed. A message can start a turn there or reach a ready CLI during a turn. Delivery failures go back to the sender. See [agent app access](agent-access.md).

The CLI owns conversation context, compaction and continuation. Vorkspace resumes the saved provider session. If the CLI explicitly reports that it no longer exists, the next Send starts a new session in the same conversation. Connection and sign-in errors preserve the binding. A provider change starts a fresh native session with a short, local recap on the next ordinary message. The recap can include excerpts from the last two prompts, the last answer and edited file paths. It stays local until the next ordinary message to the destination provider. Choose **Omit recap** before sending to leave that context out. A failed launch leaves the previous session available when switching back if the handoff is still pending.

Quitting Vorkspace leaves accepted turns with a local runner. Reopen to see the result, answer a pending request or use Stop. Bot actions that use Vorkspace itself, including peer messages, need the app running and connected. Hiding the main window leaves the app running. If the runner itself dies, check any unconfirmed input before sending another copy.

For user-directed sharing, **Handoff** opens a new chat with another provider and includes a brief recap when you send your next instruction.

## Accounts and limits

Each provider uses the same signed-in identity across projects. The CLI owns its credentials.

When a CLI reports a rate limit, the conversation shows the reset time if supplied. If the refused prompt is in the composer, use **Send** to try it again. When the composer is empty and the provider session is still available, **Retry now** asks the agent to continue. Vorkspace does not schedule a retry.

By default a finished turn releases its provider process. **Keep Codex ready** in **Settings → Providers** can retain up to five idle Codex processes for three minutes each. An ordinary chat can reuse a healthy process when its executable, project, native session, launch environment and settings match. A Bot gets a fresh process and scoped permission for each turn. Claude Code and omp also start a new process on each turn. Starting a new process can resume the same native conversation.

## CLI updates

By default, Vorkspace checks its selected installations of Claude Code, Codex, and omp at launch and uses their existing install methods. It skips hidden providers and leaves an installation alone while Vorkspace is using it for a turn or sign-in. For native Claude Code, Vorkspace waits until Claude’s stable release is newer before asking Claude Code to update through its configured release channel. The update notice appears after the selected CLI reports a newer version. For an omp package installed under the default Bun directory, Vorkspace keeps the launcher and matching native packages on the same version. Stable-only installers leave prereleases to their original update channel.

Turn off **Automatically update CLIs** in **Settings → Providers** to review updates before installing them. **Settings → General → Check CLI updates** checks on demand and reports available updates, copies Vorkspace cannot update, and checks it could not complete. For a copy managed by another application, use that application’s updater.

[Plain English guide](eli5/providers.md) · [Storage](data-storage.md) · [Build locally](building.md)
