# How Vorkspace works

## Your workspace

The main window holds your projects, Bots and chats. Tabs can contain several panes, and you can move a pane while keeping its conversation or file. The project picker changes the folder shown in Explorer and where new chats start. Existing chats keep their folder. A Bot keeps one chat even when you give it several folders. Closing the window hides it. Click the Dock icon to bring it back.

## Sending and saving

The message box saves text and attachments as you type. Send offers that draft to the provider. If the provider is already working and can accept another message, it decides how to handle it. If it cannot, the message stays in the box. An earlier send cannot clear newer typing. Use Stop to request cancellation.

You can switch tabs while work continues. A separate local process can keep an accepted turn running after you quit. Reopen Vorkspace to return to it or read the saved result. If delivery is uncertain, the app asks you to check before sending the message again.

Vorkspace saves the conversations you have in the app. Your provider keeps the sign-in and conversation context that let it resume. A finished turn can release its program and still pick up the conversation on the next Send. Bots can send messages through each other’s chats. The app starts scheduled Habits while it is open and saves reports in the Bot’s chat. [Where your work lives](data-storage.md) · [Bot access](agent-access.md)

## Reading and navigating

Chats load recent messages first and fetch older ones as you scroll or open a search result. Press ⌘F in a project chat to find text in it, even in messages that are not loaded yet. Return goes back to older matches and Esc closes the bar. Explorer follows changes in expanded folders while you are using it. Files open for reading and previewing.

Find built-in keyboard shortcuts in **Settings → Shortcuts**. Use Tab to reach common controls such as tabs and Send. VoiceOver can read the conversation and activate links. It can also announce when a turn finishes or needs your input. Vorkspace follows the Mac’s Reduce Motion setting.

[Technical guide](../architecture.md)
