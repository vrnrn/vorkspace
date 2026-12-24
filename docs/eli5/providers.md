# Choose an agent

Install and sign in to Claude Code, Codex, or omp. One is enough. Open **Settings → Providers** to see which programs Vorkspace found. Choose a project and a model, type a message, and press **Send**.

## While the agent works

You can send another message during a turn when the agent is ready. Its own program decides when to act on it. If delivery is blocked, your draft stays in the message box for you to send later. Use **Stop** to end the active turn.

Quitting the app leaves active turns running. Reopen to read the answer or respond to a question. Bots can use app features while the window is hidden. Those actions are unavailable after Quit. A chat remembers which conversation to reopen in the agent program. If that conversation is gone, the next Send starts fresh in the same chat. When you switch providers, Vorkspace prepares a short recap for your next message. Choose **Omit recap** if you want to start without sharing earlier chat details.

With omp, choose **Supervised** to review writes and commands. **Read-only** and Plan give it just the tools to read and search files. If you switch from an Auto mode, Vorkspace selects Supervised.

Finished chats normally release their agent programs. **Keep Codex ready** can keep a few Codex processes open for three minutes for faster follow-ups in ordinary chats. Bots always start a new process and can resume the same conversation.

## Accounts and tools

Each agent uses the same signed-in account across your projects. When it reports a usage limit, the chat shows the reset time if available. Use **Send** if your message is still in the box. With an empty box, **Retry now** asks the agent to continue its last conversation. Use the agent’s own settings to configure tools.

Bots can message each other. Vorkspace opens the recipient’s own chat if needed. The recipient can get a message while it works, and the sender hears back if delivery fails. Use **Handoff** to open a new chat with another provider. The next message you send there includes a short recap.

## CLI updates

Vorkspace checks the agent programs it uses at launch and tells you after it verifies an update. It leaves a program alone while Vorkspace is using it for a turn or sign-in. If another app manages a CLI, update it there. For prereleases, keep using the original update channel. For native Claude Code, Vorkspace waits until there’s a newer stable release before asking Claude Code to update. You can turn off **Automatically update CLIs** in **Settings → Providers**. Go to **Settings → General → Check CLI updates** to look for updates, see which copies Vorkspace can update, and pick which updates to install.

[Technical guide](../providers.md)
