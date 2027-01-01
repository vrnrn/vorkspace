# Setup

A new workspace opens with three short steps in front of Home. They collect a name, check the provider CLIs and choose how Chief starts. **Skip setup** leaves at any point. Nothing sends a message or starts a provider conversation.

Only a workspace with no saved settings, Bots or sessions starts with setup. To go through it again, use **Finish setup** on an empty Home or **Settings → General → Open setup**. These appear while there is a main Bot.

## Steps

1. **Name.** Chief, an off-white hexagon in a new workspace, introduces itself and asks what to call you. The field suggests the first name on your macOS account. The suggestion is saved only when you continue, and you can clear it.
2. **CLIs.** Each supported CLI shows one state. **Check again** repeats the check.
3. **Chief.** Choose the CLI, model, permissions and shared folders. Setup preselects a CLI that is signed in. **Talk to Chief** opens the conversation with the message box focused.

| State | Meaning | Next step |
| --- | --- | --- |
| **Signed in** | The CLI reported that it is signed in. | None |
| **Not signed in** | The CLI reported that it is signed out. | Run the command shown in a terminal |
| **Not found** | No executable was found in the configured path or usual locations. | Open the install guide |
| **Couldn’t check** | The CLI gave no clear answer, is being updated, or cannot report its sign-in. omp always shows this state when installed. | Follow the note in the row |

With no CLI installed, the last button is **Go to Home**. Chief’s conversation waits, because a conversation belongs to one CLI.

Chief starts in **Auto** unless you choose another mode. **Supervised** asks you before commands and file changes. omp offers Supervised here. Full access is available later in the chat.

Return continues, Tab reaches every control, and Escape goes back. Escape on the first step skips setup. Opening Settings or another page leaves setup waiting behind it. Chief’s eyes open once on the first step and stay open with **Reduce motion** on.

## Who owns each choice

| Choice | Owner |
| --- | --- |
| Name | `profile_name` in workspace preferences. Home greets you with it. Each Bot turn receives the current value as background data, so the provider sees it. |
| CLI, model and permissions | The same default provider, default model and default access preferences used for other new conversations. Chief’s conversation reads them when it is created. An existing conversation keeps its own. |
| Folders | The shared list under [Settings → Filesystem](folders.md). Each addition or removal is saved immediately. |
| Progress | `setup` in the workspace settings holds the current step. |

The first launch writes Chief and `setup` in one transaction. Finishing or skipping waits for folder changes to be saved, then removes `setup` in the same row as the preferences. Chief’s conversation is created after that. If you quit midway, the next launch opens the same step with the saved choices.

## How CLIs are checked

`accounts::status` finds the CLI with the same resolver used to run it, then runs `claude auth status` or `codex login status`. It reads only whether the CLI says it is signed in. Account details and other output are discarded. Vorkspace never reads credential files and setup never starts a sign-in.

Checks run in the background when setup opens. Each command has ten seconds to answer. Leaving setup or checking again stops the earlier commands, and late answers are ignored.

[Plain English guide](eli5/setup.md) · [Provider CLIs](providers.md) · [Home](home.md)
