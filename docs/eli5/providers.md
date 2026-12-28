# Choose an agent

Install and sign in to Claude Code, Codex, or omp. One is enough. Open **Settings → Providers** to see which programs Vorkspace found. Choose a model, type a message, and press **Send**.

## Find a skill or command

Start a message with `/` and type a few letters. Click a suggestion or use the arrow keys and **Tab**. **Esc** hides the list. You can keep writing before you send. This works in Bot chats too.

- With **Claude Code**, choose a command like `/review` if it’s available, then add what you want reviewed.
- With **Codex**, type `$` anywhere in your message to find a skill. You can also choose `/skills`. If Codex is already replying, send the skill when it finishes. Try `/model` to change models or `/permissions` to see what the agent can do.
- In a **standalone Codex chat**, use `/mention` to find a file. Send `/review` to check uncommitted changes, or type something like `/review Check the new parser for mistakes`. The review gets its own turn. Send files and skills in a separate message.
- With **omp**, the list includes the commands it shares with Vorkspace.

Use `/plan` to ask for a plan or `/compact` to make room in a long chat. The choices depend on the agent and folder. Use the agent’s own program to manage its tools and other skills.

## Can Chief write code?

Yes. Ask Chief in the usual chat. Chief can own the task or choose a teammate. The owner starts working sessions for coding and testing in your shared folders. The sessions get the ticket requirements and report back automatically. A Bot you already have keeps its own settings. If you explicitly start a team review, you may see Plan in Codex for that review.

## Team reviews

Each Bot keeps its usual chat and notes. It may remember earlier work. Use a separate Bot if that history should stay separate. For the review, Vorkspace asks the provider to read and search files, blocks its own app tools and turns off extra connections where the provider supports it. Your usual chat settings stay in place afterward. If your CLI can’t use the review settings, the review may stop before sending.

During a team review or a planning turn, Codex should pause for a decision. Answer or skip in the chat that asked. The finished plan appears in the same conversation. A timed question is optional. If Codex finishes while you are deciding, you can still read the question in chat and reply with a new message.

## Save a folder skill

Choose **Save as skill** on a successful working session whose saved result is available. Pick Codex or Claude Code, give the skill a short name and description, and write the steps you want to reuse. The draft starts empty. **Append saved result excerpt** adds part of the session’s answer only when you choose it. Review and edit those words before saving.

The preview shows the exact file and where it will go in the shared folder. Remove private details because the file can be shared or committed with your work. Saving does not ask an agent to run. The skill appears in matching open sessions, and the agent’s next command list confirms whether it can use it.

Keep the saved preview open to use **Undo save**. It removes the file only if it is still the same unchanged file and the Bot still owns the session and its folder is shared. You can continue the session and undo the save afterward. If you edit or move it, Undo leaves it alone. Closing the preview or restarting keeps the skill file in your folder.

## While the agent works

You can send another message during a turn when the agent is ready. Its own program decides when to act on it. If delivery is blocked, your draft stays in the message box for you to send later. Use **Stop** to end the active turn.

Quitting the app leaves active turns running. Reopen to read the answer or respond to a question. Bots can use app features while the window is hidden. Those actions are unavailable after Quit. A chat remembers which conversation to reopen in the agent program. If that conversation is gone, the next Send starts fresh in the same chat. When you switch providers, Vorkspace prepares a short recap for your next message. Choose **Omit recap** if you want to start without sharing earlier chat details.

With omp, choose **Supervised** to review writes and commands. **Read-only** and Plan give it just the tools to read and search files. If you switch from an Auto mode, Vorkspace selects Supervised.

When a turn finishes, its agent program closes. Send another message to continue the same conversation.

## Sign-in and tools

Each agent uses the same signed-in account across your folders. When it reports a usage limit, the chat shows the reset time if available. Use **Send** if your message is still in the box. With an empty box, **Retry now** asks the agent to continue its last conversation. Use the agent’s own settings to configure tools.

Bots can message each other. Vorkspace opens the recipient’s own chat if needed. The recipient can get a message while it works, and the sender hears back if delivery fails. Use **Handoff** to open a new chat with another provider. The next message you send there includes a short recap.

## CLI updates

Vorkspace checks the agent programs it uses at launch and tells you after it verifies an update. It leaves a program alone while Vorkspace is using it for a turn or sign-in. If another app manages a CLI, update it there. For prereleases, keep using the original update channel. For native Claude Code, Vorkspace waits until there’s a newer stable release before asking Claude Code to update. You can turn off **Automatically update CLIs** in **Settings → Providers**. Go to **Settings → General → Check CLI updates** to look for updates, see which copies Vorkspace can update, and pick which updates to install.

[Technical guide](../providers.md)
