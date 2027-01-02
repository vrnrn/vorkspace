# Checking changes

Install `cargo-nextest` and run `npm run check` from the repository root. For a shorter Rust test run, use `npm run check:fast`. These commands also check build tools and catch broken documentation links.

Database tests and local stand-ins for provider programs use disposable data. They check submit, cancel, and recovery behavior, including keeping text you typed after a send. For a hands-on check, pick a fresh `VORKSPACE_DEV_DATA_DIR` and run `npm run dev -- --dev-data --chat-fixture`. Try opening a file from chat, finding and copying text, and editing the test file in another app to see the viewer refresh.

To try the live process path with a signed-in provider, send a prompt and quit while it is replying. Type **r** then Enter in the shell running npm to reopen with the same practice data. Check that you can see the reply again. Try **Stop** on a separate active request. Provider sign-in and native CLI history are stored separately from the practice database.

Start typing in an empty chat. Press **⌘F**, search for a word and press **Escape**. Your draft should still be there. Try the same thing while a session is working. Switch to another pane and back before pressing **Escape**. Find should close and the work should continue.

Add a reminder on Home and ask Chief to add another. Both should stay on your list until you check them off. Share one with a Bot and check that the Bot gets just that item. Compare Home and Analytics with the same dates and prices. Reopening a chat should leave the total unchanged.

Start with fresh practice data and go through [setup](setup.md). Quit halfway and check that you come back to the same screen.

Try a build in a fresh practice folder. Ask Chief a question first, then ask for working software. Follow the task under **Tasks**, open a linked session and send Chief a separate message while it runs. After reopening the app, check the work log and the final result.

Screenshots use a Metal-capable Mac and an output folder you choose. `npm run benchmark:native` measures a large pretend conversation in an invisible window. It measures how much CPU work a frame takes. The separate Metal measurement also includes drawing and reading back the pixels.

`npm run load:native` keeps six pretend agents busy, cuts the app off in the middle and opens it again. Afterward every word must be saved exactly once. It also prints how much memory, processor time and disk writing the work took.

Run `VORKSPACE_LOAD_HOME=1 npm run load:native` to check that Home stays selected after the app restarts and all six tabs are still there.

Use `VORKSPACE_LOAD_HOME=decisions npm run load:native` to leave two chats waiting for you during the restart. The test opens both chats from Home. It answers a question in one and denies a command in the other. It checks that each chat gets its own reply even when both requests have the same number.

Test installing updates with spare copies of the app and its data. A damaged update should be refused, and a good update should reopen with its saved settings and drafts.

To check chats on another Mac, put the same build on both Macs and run it with `--remote` and `--check-data`. It reports how long connecting and opening chats takes.

The pictures in the README are drawn by the app itself, filled with made-up chats and tasks. If the design changes, a test can draw them again. See [testing](../testing.md).
