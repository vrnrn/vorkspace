# Home and decisions

Click **Home** on the left or press **⇧⌘H**. Your tabs stay open. You also land here when you close the last tab. The first time, Chief walks you through a [short setup](setup.md). If you skip it, choose **Finish setup** here later, or use **Set up providers** and **Add folder**. Chief is already on your team. You can ask Chief for help without creating another Bot.

Put your name in **Settings → Profile** if you’d like Home to greet you by name. Your Bots will know it too. Clear it to go back to a greeting without your name.

Watch the line at the end of the Vorkspace logo, at the top of the sidebar. If it’s stretching, something is working. Sand means someone needs you or a result needs checking, pink means a session failed, and sage means there’s finished work you haven’t read. Open that session and the color goes away. The logo isn’t a button. It’s just there to tell you how things are going.

When a Bot is working, its running sessions appear under its name in the sidebar. Click one to watch. They go away when they finish.

**Needs you** shows who’s waiting. Click a name to go straight to the chat that asked. If Chief has two requests, you’ll see one row for Chief. You can also answer directly in a chat that’s already open. If a notice is in the way, close it. The question stays on Home. **Active tasks** shows work already under way. Click a ticket to read it.

**To read** is your catch-up list for sessions and Bot chats. Click a Bot’s name to open its chat. Failures come first, in pink. **Check result** means the app couldn’t tell whether the work finished. Check the chat before you try again. Replies you haven’t seen come last, in green. Open one and it leaves the list. The list is still there after you close and reopen the window.

Press **⌘J** to jump to the next thing waiting for you. It goes through questions and requests first, including any you left open before quitting, then works through **To read**.

If a session or Bot chat fails, **Continue** asks it to pick up where it stopped. If your message failed, **Edit prompt** puts it and its files back in the box. You decide whether to send it again. If you reopen the app, you can pick up an interrupted reply as long as you haven’t tried to send anything else. If the message might already have gone through, check the chat. An empty message box has a **Restore a copy** button. If the message is still in the box, **Keep draft** saves it for later without sending. If **Retry save** appears, your choice is still waiting to be saved. Clicking it keeps your edits and never sends your message.

## Keep a personal list

Choose **Add item** on Home. You can add a date, a time, both or neither. A time like **2:30 pm** by itself means today. Overdue dates stand out. They won’t send an alert or start a Bot.

Scroll inside **Action items** to see a long list. Click an item to change or delete it. Check it off when you finish. **Show completed** lets you bring it back.

Choose **Send to Bot** and pick a name to share just that item and its deadline. You still decide when to check it off.

Try “Chief, put ‘Review the release notes’ on my list for tomorrow at 2:30 pm.” Chief can add that entry and gets a confirmation. Vorkspace doesn’t show Chief the rest of your list. You decide what to edit, check off, delete or send to a Bot.

## What did the work cost?

Hover over the little squares on Home to see how many tokens you used. In **API cost**, choose **Today** to compare today so far with yesterday. Click the **API cost** total or **Analytics** above Settings. In **Usage**, pick a time range and see which Bots, tasks or models used the most. **Execution** shows what’s running and who reported back.

The dollar amount estimates what the saved work would cost at today’s standard API rates. Your actual bill can differ. Opening a conversation again doesn’t add to the total. Claude’s totals include its helpers and background replies when it shares the numbers for each model. When Claude only reports the main reply, or a chat reopens without a previous count, Vorkspace counts just that reply. This keeps old work out of the new total. A dash means a price is missing. You still see the tokens. Open **Model pricing** to check the rates or refresh them. Vorkspace checks the [pricing file](../../pricing/models.json) on GitHub’s `main` branch once a day when you use these pages. Offline, it keeps using the prices it has.

## Can I mostly talk to one Bot?

Yes. Click **Ask Chief** or choose Chief in the sidebar. You can just talk, or ask for something concrete like “Add undo to the editor and test what happens when two people edit the same line.” Choose **Settings → Filesystem** to give the whole team access to the folders they need.

Chief can take the job or give it to a teammate. The Bot doing the work writes down what changed and what it checked. Replies come back to Chief automatically. You never have to collect reports yourself. Vorkspace keeps routine progress updates quiet while Chief waits for the rest of that job.

## What’s the difference between a Task and a session?

A **Task** is the job. It says who owns it and what counts as finished. An **Epic** groups related jobs, such as adding undo, redo and a history panel.

A **session** is a conversation with Codex or Claude. One session could make the change while another checks for mistakes. Both belong to the same Task. You can keep talking to Chief while they run.

Choose **Tasks** to see progress or **Sessions** to read the conversations. By default the team can run six working sessions at once, with up to three per Bot. Extra sessions wait their turn. You can change both numbers in **Settings → Execution**.

Watching a session and want to ask a question? Select **Ask Chief** or the name of the Bot doing that work. You can also click the task number to see the whole ticket. Anything you typed stays in the session. You can add files to what you’re writing with **+**.

Need a break before the next batch? Choose **Analytics → Execution → Pause queue**. Work already running can finish. You can keep talking to Chief. Open a task under **Waiting sessions** if you want to cancel it. Even after a restart, new sessions wait until you choose **Resume queue** on Home or in Execution. If the button says **Retry pause**, the queue is still running. If it says **Retry resume**, the queue is still paused. Click again when you’re ready.

**Analytics → Execution** shows what’s running. Select a title to jump to that chat. Use the arrow beside its process count to see which tools use the most CPU and memory. Chats with you can run even when all the team’s work slots are full.

## Who adds people to my team?

You do. Chief starts with room for five teammates. If Chief thinks you’ll need someone regularly, you’ll see the suggestion in Chief’s chat. Read why Chief wants to hire them. Choose **Hire** or **Keep current team**. Chief can keep working while you decide. Adding someone beyond the budget requires an explanation and a separate choice to **Add a seat and hire**.

Choose **Archive Bot…** in a Bot’s settings to remove it from the active team. Open tasks go to your main Bot. If you want to archive the main Bot and it has open tasks, pick a new main Bot first. Check **Home → … → Team history** to review recent changes or restore a Bot with its memory, chat and documents. Restoring can start its scheduled habits again.

On **Home**, you can pick another main Bot in the **…** menu at the top. When no main Bot is selected, look for **Choose main Bot**, **Main Bot and team history** or **Team history** at the top of Home. Changing your main Bot or resetting its chat clears its old hiring suggestions. You can see what expired in **Team history**.

## What needs an answer?

When Chief asks a question, choose **Reply** and type your answer as usual. The question stays open until your message goes through. If it belongs to a Task, the Task records that you replied. Your words stay in chat. Resetting the chat closes an unanswered question and leaves the Task blocked.

A Bot or working session may show a form or ask permission to run something. In that conversation, use the arrows to switch requests. You can start a form, check another chat and return to the same draft. If a file is covering the conversation, choosing the request brings the chat back and keeps the file open. Scroll in a short pane to reach the buttons. **Find unanswered** takes you to missing answers. **Skip all** skips the form. **Pause timer** gives you more time on that question. A Bot can still finish on its own.

Read the proposed action and choose **Allow once** or **Deny**. If the connection drops, wait for the current request to come back. Unsent form answers can be lost when you quit.

If a finished report couldn’t reach Chief, follow the instructions in Chief’s chat and choose **Retry delivery** when available. You don’t need to run the job again.

## Are there more columns?

If a table is too wide for the chat, look just below it. The arrows show where more columns are hiding. Click an arrow or scroll sideways to see them.

## What happened to my request?

In **Analytics → Execution → Bot requests**, you might see **Session failed** and **Report received** together. That means the Bot got the failure report. If the app can’t tell whether a report arrived, it asks you in that chat. Choose **Mark received** or **Send again**. When a Bot stops its own session, it already knows what happened. Choose your original message to see who picked up each part and read their results. For long requests, page through the work to see each result. Open a result to see it in the chat. If the original has changed or disappeared, the app leaves that link out.

## Check a file on a schedule

To have a Bot check a file regularly, open its [Habit settings](agent-access.md) and choose **Only when changed**. The first check remembers the file. Later checks can run the Habit when its contents change. If Vorkspace recognizes the Habit’s own edit, it skips that repeat.

[Technical guide](../home.md) · [Shared folders and Bots](folders.md)
