<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/branding/Banners/Readme-Clear.svg">
    <img src="docs/branding/Banners/Readme-Clear-Graphite.svg" alt="vorkspace" width="100%">
  </picture>
</p>

<h3 align="center">A team of coding agents for your Mac.</h3>

<p align="center">
  Tell Chief what you want. It does the work or shares it out,<br>
  and comes back when it’s done or when it needs you.
</p>

<p align="center">
  <a href="https://vorkspace.vrnrn.com"><b>Website</b></a> &nbsp;·&nbsp;
  <a href="https://vorkspace.vrnrn.com/docs/download"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="https://vorkspace.vrnrn.com/docs/"><b>Docs</b></a>
</p>

<p align="center">
  <img src="docs/assets/team.png" alt="Chief’s chat on the left reports that an export bug is fixed. On the right, the session that fixed it shows each file it read, its edit and the tests it ran." width="100%">
</p>

## What you get

**A small team.** Chief is the Bot you talk to. Add teammates as you need them, each with a name, a specialty, its own instructions and a memory you can read and edit. Give one a habit and it repeats that work on a schedule.

**Work you can follow.** Every file read, edit and command is a line you can open. Split the window to watch a session beside Chief’s chat. Change your mind halfway and Chief passes the correction on.

**One place to look.** Home lists who needs an answer, what failed and what you haven’t read. Press <kbd>⌘J</kbd> to go through them one by one.

**Done means done.** A task keeps its owner, its sessions, a dated log and a list of what counts as done. Teammates stop at *In review*. Only you or Chief can close it.

<p align="center">
  <img src="docs/assets/tasks.png" alt="The task board, with columns for To do, In progress, Waiting and Closed. Each card shows its owner." width="100%">
</p>

**You set the limits.** Choose the folders your team works in. Let Bots get on with it while an AI reviewer checks what’s allowed, or have them ask you first.

**A real Mac app.** Written in Rust on AppKit, Core Text and Metal.

<details>
<summary><b>Everything else</b></summary>
<br>

- Tabs, splits, Quick Open, and search across conversations, files and folders
- A file viewer with highlighted code and rendered Markdown, SVG and HTML
- Charts, drawings and Mermaid diagrams inside chats
- Attachments, image markup, dictation, plan mode, and your CLI’s own commands and skills
- Drafts that save as you type, and turns that keep running after you quit
- Handoff from one CLI to another, with a short recap
- Token use and estimated API cost by model
- Your own to-do list, which Bots can’t read unless you send them an item

</details>

## Bring your own CLI

Vorkspace runs the coding agent you already have, signed in as you and billed as usual. One is enough.

| CLI | Sign in |
| --- | --- |
| [Claude Code](https://code.claude.com/docs/en/quickstart) | `claude auth login` |
| [Codex](https://learn.chatgpt.com/docs/codex/cli) | `codex login` |
| [omp](https://omp.sh/docs) | Run `omp` and follow its setup |

There’s no Vorkspace account and no Vorkspace server. Your chats, tasks and Bots stay on your Mac. Your CLI talks to its provider just as it does in Terminal. Read more in [data and privacy](https://vorkspace.vrnrn.com/docs/data-and-privacy).

## Install

You need a Mac with Apple silicon and macOS 26 or later.

[Download Vorkspace](https://vorkspace.vrnrn.com/docs/download), drag it to Applications and open it. The app isn’t notarized by Apple, so macOS will probably block it the first time. The download page shows how to allow it.

## Build it yourself

You also need Xcode with the macOS 26 SDK and Metal Toolchain, Rust through `rustup`, Node.js 24 or later, and Python 3.

```sh
git clone https://github.com/vrnrn/vorkspace.git
cd vorkspace
npm run dev
```

Type `r` then Enter to rebuild and reopen. Add `-- --dev-data` to keep test data apart from your own.

| To | Read |
| --- | --- |
| Package the app or run every check | [Building](docs/building.md) and [testing](docs/testing.md) |
| Find your way around the code | [Architecture](docs/architecture.md) and the [repository map](docs/repository.md) |
| Read it in plain English | [The ELI5 guides](docs/eli5/README.md) |
| Send a change | [Contributing](CONTRIBUTING.md) |
| Report a security problem | [Security](SECURITY.md) |
| Use the logo | [Branding](https://vorkspace.vrnrn.com/branding) |

## License

Free to use, change and share, at home and at work. You may not sell it.

The terms are the MIT License with the Commons Clause. The source is public, but this isn’t an OSI-approved open source license. See [LICENSE](LICENSE). Code from other authors keeps its own license, listed in [NOTICE](NOTICE).
