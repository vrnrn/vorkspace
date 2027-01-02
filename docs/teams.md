# Teams

A workspace starts with one team, led by Chief. Add another when you have a second kind of work that Chief has no reason to know about, such as video production beside software. Each team has its own lead, Bots, folders and tasks. The teams work side by side and none of them reports to another.

## Add a team

Choose **New team** under the Bots in the sidebar. Name the team and its lead, then add the folders it works in. The lead opens straight away with the app’s default provider, model and access for new Bots. Nothing is sent until you write to it.

With one team, the sidebar lists its Bots under **Bots**. With more, each team’s Bots sit under its name:

- Click the name to fold or unfold the team. A folded team still shows how many sessions are running and whether anything needs you.
- Use **+** beside the name to add a Bot to that team. Dragging reorders Bots within a team.
- Right-click the name, or use its **…** button, for **Team settings** and **Remove team…**. Team settings holds the name, folders, default model and session limit. Your first team is called **Team 1** until you rename it there.

With the sidebar collapsed, a thin line separates the teams.

## What a team keeps to itself

| Part | How it works |
| --- | --- |
| Lead | The lead does for its team what [Chief](home.md#start-with-chief) does for the first one. It assigns tasks, asks you questions and proposes hires. |
| Bots | A Bot belongs to one team. Bots find and message only their own teammates. Each team has its own hiring budget. |
| Folders | Bots and their working sessions are given their own team’s folders. Two teams can share a folder. **Settings → Filesystem** lists the folders of every team. |
| Tasks and epics | Bots list, read and change only their own team’s. You see all of them. If you assign a task to a Bot on another team, the task moves there and leaves its epic. |

A session you start yourself gets the folders of the team whose folder it is in. If several teams list that folder, the first one in the sidebar applies.

Folders guide what each team works on. They are not a wall against a Bot that reads elsewhere on your Mac. See [provider access](agent-access.md#shared-folders) for what each mode enforces.

A lead can message another team’s lead only while it is answering you in its own chat, and its instructions say to do so only when you ask. Such a message is a request between two Bots. It assigns no task.

## See every team’s work

Home, search, Analytics and Settings cover every team. Once there is more than one, Home, **Tasks** and **Sessions** name the team beside each item, and **Tasks** and **Sessions** gain a **Team** filter. Choosing a team narrows the owner filter to it, and on **Tasks** the epic filter too. A new task then starts with that team’s lead as owner. A new epic asks which team it belongs to.

## Set a team’s limits

In **Team settings**:

- **Sessions at once** caps the working sessions that team can run, so a busy team leaves slots for the others. It is a share of the limits in **Settings → Execution**, which still apply to everyone. Extra work waits in the queue. Lowering the limit lets running sessions finish.
- **Default model** is what Bots you add to the team start with. Without one, they use the app’s default. Bots the lead proposes start with the lead’s own model. Existing Bots keep theirs.

## Remove a team

Archive the team’s other Bots and close its open tasks, then choose **Remove team…**. The lead is archived with the team. Folders, files, chats and finished tasks stay. **Team history** on Home can restore an archived Bot. If its team is gone, it joins the first one.

The first team stays. Choose its lead from the **…** menu on [Home](home.md).

[Plain English guide](eli5/teams.md) · [Folders and tasks](folders.md)
