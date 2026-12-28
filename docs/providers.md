# Provider setup

Install and sign in to a supported local CLI. Choose a model and send a message. Share working folders with the team from **Settings → Filesystem**. **Settings → Providers** shows detected CLIs and lets you configure a binary path, choose a default model, and hide models from the picker. The available models and effort levels come from each provider.

| CLI | Sign-in |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/quickstart) | Run `claude auth login`, or use **Sign in** when a chat asks for it. |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | Run `codex login`, or use **Sign in** when a chat asks for it. |
| [omp](https://omp.sh/docs) | Configure your provider account in omp. |

## Sending a message

Click **Send** to start a turn or add a message to the active turn when the provider is ready. The CLI decides how to handle input during a turn. If startup, an approval, a question, or an outstanding delivery blocks a send, the draft stays in the composer for you to send when ready. **Stop** requests cancellation of the active turn.

`/plan` applies a planning instruction to a new turn. `/compact` asks the selected CLI to compact an idle session where supported. Configure tools such as MCP servers and general skill availability in the provider CLI. Vorkspace can also save a reviewed [folder skill](#save-a-folder-skill) from a successful working session.

In omp, **Supervised** asks before writes and commands. **Read-only** and Plan restrict the available tools to reading and searching files. **Full access** selects omp’s automatic approval mode, subject to its own rules. Choosing omp from a chat using Auto or Auto-accept edits selects Supervised because omp offers different permissions.

Independent Bots can message each other through the app bridge. Vorkspace opens the recipient’s own chat as needed. A message can start a turn there or reach a ready CLI during a turn. Delivery failures go back to the sender. See [agent app access](agent-access.md).

The CLI owns conversation context, compaction and continuation. Vorkspace resumes the saved provider session. If the CLI explicitly reports that it no longer exists, the next Send starts a new session in the same conversation. Connection and sign-in errors preserve the binding. A provider change starts a fresh native session with a short, local recap on the next ordinary message. The recap can include excerpts from the last two prompts, the last answer and edited file paths. It stays local until the next ordinary message to the destination provider. Choose **Omit recap** before sending to leave that context out. A failed launch leaves the previous session available when switching back if the handoff is still pending.

Quitting Vorkspace leaves accepted turns with a local runner. Reopen to see the result, answer a pending request or use Stop. Bot actions that use Vorkspace itself, including peer messages, need the app running and connected. Hiding the main window leaves the app running. If the runner itself dies, check any unconfirmed input before sending another copy.

For user-directed sharing, **Handoff** opens a new chat with another provider and includes a brief recap when you send your next instruction.

## Commands and skills

Type `/` at the start of a message in a standalone chat or a Bot chat. Filter by name, alias or description. Use the arrow keys and **Tab** or click a row. **Enter** accepts an exact command or a row you navigated to. Otherwise it submits the text as written. **Esc** closes suggestions without changing the draft.

- **Codex** lists enabled skills for the chat’s working directory through `skills/list`. Type `$` at a word boundary in a message or choose `/skills`. A selection inserts `$name` and includes the path returned by Codex when the turn starts. Send a selected skill after the current reply so Codex loads its instructions. Removing the mention, switching providers or reloading the draft discards the path. Manually typed and restored `$name` text goes to Codex as written.
- **Codex shortcuts** include `/model` and `/permissions`, which open Vorkspace menus. In a standalone chat, `/mention` opens the file picker and `/review` starts an inline Codex review of uncommitted changes. Text after `/review` becomes custom review instructions. Reviews use `review/start`, run in their own turn, and accept no Plan mode, attachments or selected skills. A pending handoff waits for the next regular message. If there is also a skill called `review`, use `$review` for that skill.
- **Claude Code** advertises commands and skills during initialization and can update the list when a session starts. Bot discovery includes the same shared folders as a turn. A selected `/name` stays at the front of the message. Claude interprets arguments such as `@file`. Attached files and images go in separate user content blocks before the command. If a Claude command has the same name as a local action, use `/claude:plan` or `/claude:compact`. Bot commands get the app manual separately. A pending provider recap waits for the next ordinary message.
- **omp** continues to use the commands advertised by its RPC connection. `/omp:plan` and `/omp:compact` select provider commands with those names.

A focused picker loads the provider list in the background without sending a prompt or resuming a chat. A chat reuses recent results for 30 seconds. A provider switch clears the list. The CLI determines which commands and skills are available in a given directory. Terminal interface controls may be absent. Standalone chats also complete `@` file mentions. Bot chats leave `@` text alone.

## Building with Chief

An [ordinary request to Chief](home.md#start-with-chief) uses the conversation’s own provider and permissions. A new specialist receives a separate conversation and starts with planning turned off. Existing Bots keep their own settings. Normal builds can edit files and run tests within those settings. A [team review](#team-review-access) is a separate, explicitly started read-only workflow.

When Codex reports version 0.180 or later, Vorkspace sends app instructions and background material in `additionalContext` for new turns and live input. The visible prompt carries the user’s message or the teammate’s request. File contents, reports and technical notes stay separate from app instructions. Older CLIs receive the combined context in the prompt. The native Bot tools for teammates, questions, epics, tasks and sessions use the same [app permissions](agent-access.md#app-permissions) as their CLI equivalents. Static instructions tell the primary Bot to coordinate in chat and dispatch hands-on work to provider sessions. A working session receives its brief and a snapshot of its ticket’s title, description, criteria and revision. The ticket and brief stay outside trusted instructions. Working sessions have no access to Bot controls.

## Team review access

Vorkspace derives the review settings in the runner from the assigned Bot and its saved goal message. The CLI keeps its conversation and Bot notes. Vorkspace passes only the selected folder, removes the app and visual tool connections, and replaces the regular command guide with review instructions for that turn.

- Codex opens a read-only thread or resumes the Bot’s existing one. Vorkspace turns off hooks, apps, plugins and additional agents for that process. It asks Codex for the effective tool configuration for this working directory and disables each listed MCP server by name on the thread. If Codex cannot provide that list, the review stops before submitting the prompt. Server credentials and settings are omitted from the outgoing overrides.
- For a Codex team review, Vorkspace uses Plan collaboration for that turn with instructions to return a report and ask for any needed decisions through the blocking user input tool. The Bot’s ordinary Plan preference stays unchanged. A model must be selected or returned by Codex to set this mode. Explicit Plan turns also ask Codex to wait for decisions. Vorkspace displays the completed plan as a chat message, separate from the progress checklist. Blocking requests wait for an answer or a skip. An optional question can remain visible while the Bot continues. When Codex finishes normally, any open optional questions missing from the transcript are saved as text. Reply with a new message to continue. The expired form no longer appears on Home.
- Claude Code uses restricted mode, strict MCP configuration, Plan permissions and the Read, Glob and Grep tools. User hooks, artifact publication, the Chrome connection and slash commands are disabled for this invocation.
- omp uses its read-only tool set.

The installed CLI must support these options. Provider restrictions still depend on the CLI and managed policies. The existing Bot conversation can include earlier information from earlier work. Use a separate Bot when the review needs separate history. Codex MCP confirmation forms are declined on read-only and Plan turns. Ordinary supervised conversations still ask for a decision.

## Save a folder skill

Choose **Save as skill** on a successful working session with an exact saved result. The session must still belong to its Bot and its folder must still be shared. Choose Codex or Claude Code, enter a name and description, and write the reusable steps. The draft starts empty. **Append saved result excerpt** explicitly adds up to 4,000 characters from the proven result for review. Ordinary navigation preserves the open preview.

Review the complete file and destination before choosing **Save folder skill**. Codex uses `.agents/skills/<name>/SKILL.md` and Claude Code uses `.claude/skills/<name>/SKILL.md` within the session’s folder. Names use lowercase letters, digits and single hyphens, up to 64 characters. Reserved names, known command collisions, existing skill directories and symlinked destinations are refused. The complete file is limited to 16 KiB. Remove private details before saving because this is a file that may be committed or shared.

Save publishes a complete new file without replacing an existing name and starts no provider turn or discovery process. Matching open session composers receive the new command immediately. The next provider inventory replaces that temporary publication entry and determines whether the skill remains available. Discovery and selected-skill behavior otherwise follow the provider rules above.

**Undo save** removes only the unchanged file created by that preview, while the same Bot owns the source session and the folder is still shared. Continuing that session keeps Undo available but prevents saving a new skill from the older attempt. An edited, replaced or moved file is left alone. Unrelated files in the skill directory are retained. Undo updates matching composer catalogs without starting a provider. Closing the preview or restarting keeps the file and ends that preview’s Undo option.

## Sign-in and limits

Each provider uses the same signed-in identity across shared folders. The CLI owns its account and credentials. When a turn fails because the CLI is signed out, the chat offers **Sign in**, which starts the CLI’s own browser sign-in.

When a CLI reports a rate limit, the conversation shows the reset time if supplied. If the refused prompt is in the composer, use **Send** to try it again. When the composer is empty and the provider session is still available, **Retry now** asks the agent to continue. Vorkspace does not schedule a retry.

A finished turn releases its provider process. The next turn starts a fresh process and can resume the same native conversation. Bot permissions are scoped to the active turn.

## CLI updates

By default, Vorkspace checks its selected installations of Claude Code, Codex, and omp at launch and uses their existing install methods. It skips hidden providers and leaves an installation alone while Vorkspace is using it for a turn or sign-in. For native Claude Code, Vorkspace waits until Claude’s stable release is newer before asking Claude Code to update through its configured release channel. The update notice appears after the selected CLI reports a newer version. For an omp package installed under the default Bun directory, Vorkspace keeps the launcher and matching native packages on the same version. Stable-only installers leave prereleases to their original update channel.

Turn off **Automatically update CLIs** in **Settings → Providers** to review updates before installing them. **Settings → General → Check CLI updates** checks on demand and reports available updates, copies Vorkspace cannot update, and checks it could not complete. For a copy managed by another application, use that application’s updater.

[Plain English guide](eli5/providers.md) · [Storage](data-storage.md) · [Build locally](building.md)
