# Checking changes

Install `cargo-nextest` and run `npm run check` from the repository root. For a shorter Rust test run, use `npm run check:fast`. These commands also check build tools and catch broken documentation links.

Database tests and local stand-ins for provider programs use disposable data. They check submit, cancel, and recovery behavior, including keeping text you typed after a send. For a hands-on check, pick a fresh `VORKSPACE_DEV_DATA_DIR` and run `npm run dev -- --dev-data --chat-fixture`. Try opening a file from chat, finding and copying text, and editing the test file in another app to see the viewer refresh.

To try the live process path with a signed-in provider, send a prompt and quit while it is replying. Type **r** then Enter in the shell running npm to reopen with the same practice data. Check that you can see the reply again. Try **Stop** on a separate active request. Provider sign-in and native CLI history are stored separately from the practice database.

Screenshots use a Metal-capable Mac and an output folder you choose. `npm run benchmark:native` measures a large pretend conversation in an invisible window. It measures how much CPU work a frame takes. The separate Metal measurement also includes drawing and reading back the pixels.

`npm run load:native` keeps six pretend agents busy, cuts the app off in the middle and opens it again. Afterward every word must be saved exactly once. It also prints how much memory, processor time and disk writing the work took.

Test installing updates with spare copies of the app and its data. A damaged update should be refused, and a good update should reopen with its saved settings and drafts.
