# How Vorkspace works

## Your workspace

The main window holds shared folders, Bots and chats. Tabs can contain several panes, and you can move a pane while keeping its conversation or file. The folder picker changes the folder shown in Explorer and where new chats start. Existing chats keep their folder. Every Bot can work in the folders you share under **Settings → Filesystem**. Each has one chat where you can reach it. A task keeps track of an outcome. Chief or a teammate can start new sessions to build and check it. You can still chat with Chief while they run. The owner checks the results and closes the task. Open **Tasks** for the work log or **Sessions** to read the conversations behind it.

Closing the window hides it. Click the Dock icon to bring it back.

## Sending and saving

The message box saves text and attachments as you type. Send shows your message in the chat and offers it to the provider. If the provider refuses it, the message comes back to the box. If the provider is already working and can accept another message, it decides how to handle it. If it cannot, the message stays in the box. An earlier send cannot clear newer typing. Use Stop to request cancellation.

You can switch tabs while work continues. A separate local process can keep an accepted turn running after you quit. Reopen Vorkspace to return to it or read the saved result. If delivery is uncertain, the app asks you to check before sending the message again.

Vorkspace saves the conversations you have in the app. Your provider keeps the sign-in and conversation context that let it resume. A finished turn can release its program and still pick up the conversation on the next Send. Bots can send messages through each other’s chats. The app starts scheduled Habits while it is open and saves reports in the Bot’s chat. [Where your work lives](data-storage.md) · [Bot access](agent-access.md)

## Chats on another Mac

You can look at the chats saved by Vorkspace on another Mac. Start the app with `--remote` and the name you use for that Mac with `ssh`. Both Macs need the same build of Vorkspace, and the other one must have been opened at least once.

The window only shows saved chats. You cannot send messages from it yet. New replies appear shortly after the other Mac saves them. If the connection drops, the chat you were reading stays on screen while the app tries to connect again.

Your Mac’s normal SSH login protects the connection. Vorkspace does not open itself to the network.

## Reading and navigating

Chats load recent messages first and fetch older ones as you scroll or open a search result. Press ⌘F in a Bot chat or session to search older messages too. Return or ⌘G takes you to the next older match. If a tool found the text, you’ll see the matching line under its name. Esc returns you to your draft. Explorer follows changes in expanded folders while you are using it. Files open for reading and previewing.

Find built-in keyboard shortcuts in **Settings → Shortcuts**. Use Tab to reach common controls such as tabs and Send. VoiceOver can read the conversation and activate links. It can also announce when a turn finishes or needs your input. Vorkspace follows the Mac’s Reduce Motion setting.

[Technical guide](../architecture.md)
