# Setup

A new workspace opens as Chief’s face: an off-white window with two large eyes. Two short screens ask what to call you and how Chief should work. Then you can type your first message. Setup opens in a small window of its own. Later launches fill the screen. Nothing is sent and no provider conversation starts during setup.

Only a workspace with no saved settings, Bots or sessions starts with setup. If you skip it, Home offers **Finish setup** while the workspace is empty. Adding a folder, starting a session or adding a teammate hides that link. **Settings → General → Open setup** goes through it again at any time, while there is a main Bot.

Chief is only the name your main Bot starts with. Change it in **Bot settings**, and setup, Home and the chat use the new one.

## Screens

1. **Hi, I’m Chief.** The name field suggests the first name on your macOS account. The suggestion is saved only when you choose **Continue**. You can clear it.
2. **How should I work?** Choose **Get on with it** or **Ask me first**. Then pick the CLI Chief should use. None is picked for you, and your choice becomes the default. **Talk to Chief** opens the conversation with the message box focused.

| Choice | Access mode | What it means |
| --- | --- | --- |
| **Get on with it** | Auto | An AI reviewer decides what’s allowed. You can read the work in the chat. |
| **Ask me first** | Supervised | You approve commands and file changes. |

**Get on with it** is selected unless you already have another default. omp has no AI reviewer, so with omp that choice is off and Chief always asks first. Change the model and [shared folders](folders.md) later in the chat and in Settings. The CLI’s own default model applies until then.

**Skip setup**, at the bottom right, leaves from either screen. **Back** is at the top left of the second one. Return continues, Tab reaches every control, and Escape goes back. Escape on the first screen skips setup. Opening Settings or another page leaves setup waiting behind it.

## When no CLI is ready

All three CLIs are on offer. Picking one that isn’t ready shows what it needs, with **Check again** beside it. If none can be used, the second screen lists them instead. The question appears once one can be used.

| State | Meaning | Next step |
| --- | --- | --- |
| **Signed in** | The CLI reported that it is signed in. | None |
| **Not signed in** | The CLI reported that it is signed out. | Run the command shown in a terminal, then **Check again** |
| **Not found** | No executable was found in the configured path or usual locations. | Open the install guide |
| **Unavailable** | The program can’t run, is updating, or another program has the same name. | Check the installation or wait for the update, then **Check again** |
| **Couldn’t check** | The CLI gave no clear answer or cannot report its sign-in. | Setup still offers it, with a note |

Once the executable identifies itself as the omp coding agent, its sign-in status is **Couldn’t check**. With none installed, the way out is **Go to Home**. Chief’s conversation waits, because a conversation belongs to one CLI.

## The first message

While Chief’s conversation is empty it offers three starters. A starter fills the message box and never sends. It never replaces text you typed. The last one is about a folder. If none is shared, it opens the folder picker, shares your choice and then fills the box. If the picker cannot open or the folder cannot be saved, **Choose a folder again** reopens the picker. The draft stays untouched. The starters go away after the first message.

## Motion

The eyes open once, blink now and then and glance toward the pointer. They hold still, and set no timer, while the window is inactive or hidden, while another page covers them, or with **Reduce motion** on. When setup ends, the off-white closes into Chief’s avatar above the chat in about half a second. A key or click ends that at once. If the chat cannot open or takes longer than 1.5 seconds, the off-white just goes. If Chief has a different look, or with **Reduce motion** on, the chat simply appears.

## Who owns each choice

| Choice | Owner |
| --- | --- |
| Name | `profile_name` in workspace preferences. Home greets you with it. Each Bot turn receives the current value as background data, so the provider sees it. |
| CLI and access | Choosing a CLI or clicking an access mode sets that default for new conversations. With no saved mode, Chief starts in Auto when available and personal sessions start in Supervised. Existing conversations keep their own settings. |
| Progress | `setup` in the workspace settings holds the current screen. |

The first launch writes Chief and `setup` in one transaction. Finishing or skipping waits for pending Bot and folder changes, then removes `setup` in the same row as the preferences. Skipping also saves `setup_skipped`, which finishing later removes. Chief’s conversation is created after that. If you quit midway, the next launch opens the same screen with the saved choices.

## How CLIs are checked

`accounts::status` finds the CLI with the same resolver used to run it, then runs `claude auth status` or `codex login status`. It reads only whether the CLI says it is signed in. Account details and other output are discarded. Vorkspace never reads credential files and setup never starts a sign-in.

Checks run in the background from the first screen. Each command has ten seconds to answer. A CLI can be used as soon as its own check answers. Leaving setup or checking again stops the earlier commands, and late answers are ignored.

[Plain English guide](eli5/setup.md) · [Provider CLIs](providers.md) · [Home](home.md)
