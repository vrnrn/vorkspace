# Native session visuals

An agent can publish an interactive visual into an ordinary conversation. Ask for a chart, comparison, calculator, diagram, or 2D drawing. The visual stays in the transcript with the rest of the reply and remains usable after the turn ends. Bots use the same capability when running a conversation.

The app renders visual components directly through VorkUI. Programs describe content and interactions. VorkUI supplies fonts, colors, control appearance, spacing defaults, and responsive sizing.

## Agent workflow

Active sessions offer `visual_docs`, `visual_check`, and `visual_show` through the session's MCP server where the provider supports injected tools. Tool descriptions are short capability summaries. The full component API, styling rules, examples, and limits are returned by `visual_docs` when the agent prepares a visual. Visual instructions are not added to ordinary MCP session messages or the MCP server's initialization instructions. No permanent provider configuration is changed.

1. Call `visual_docs` with `{}` to load the reference when creating a visual.
2. Write a JavaScript function body that returns a synchronous render function.
3. Call `visual_check` with `{ "source": "..." }` and fix any reported execution or component errors.
4. Call `visual_show` with `{ "title": "Short descriptive title", "source": "..." }` during the current turn. An optional `id` identifies a publication.
5. Add supporting prose without repeating what the visual already explains.

omp uses the executable fallback. It receives a short reference until the first successful turn binds that provider conversation. The app saves a receipt for the provider conversation and executable. The full SDK is available through `visual docs` or `visual --help`.

The check executes the program and validates its native component tree and representative controls. Publishing validates again before saving the visual and acknowledging the request.

The equivalent commands work with a source file:

```sh
vorkspace-desktop visual docs
vorkspace-desktop visual check --input /path/to/explanation.js
vorkspace-desktop visual show --input /path/to/explanation.js --title "Explanation"
```

Reading the reference and checking also work outside a running app. Showing requires the capability inherited by the agent of a live session. CLI discovery supplies the executable path; it is also available to the agent through `VORKSPACE_VISUAL_EXECUTABLE`.

## Programs and native controls

```js
const state = visual.state({ quantity: 4, price: 12 });

return () => visual.column([
  visual.text("Cost explorer", { size: "title" }),
  visual.stat("Total", "$" + state.quantity * state.price),
  visual.slider("Quantity", state.quantity, 1, 20,
    value => { state.quantity = value; }),
  visual.button("Reset", () => { state.quantity = 4; }),
], { gap: 16 });
```

Handlers update local state and the app rerenders the component tree. The script interpreter persists while that view is retained. Reset recreates its initial state. `Math.random()` starts from a repeatable source-based seed, so generated example data is consistent when the program is checked or reopened. The header icons open the syntax-highlighted JavaScript source or reset the visual. Source mode offers a copy icon. Visuals grow to their full content height and scroll with the conversation. The source viewer scrolls long programs within its code pane.

| Component | Signature |
| --- | --- |
| Layout | `column(children, {gap})`, `row(children, {gap})`, `grid(children, {columns, gap})` |
| Text | `text(value, {size, color})`, `stat(label, value, {detail, color})` |
| Data | `table(columns, rows)`, `chart(type, series, {labels, height})` |
| Actions | `button(label, handler, {disabled})`, `toggle(label, value, handler)` |
| Values | `slider(label, value, min, max, handler, {step})`, `input(label, value, handler, {placeholder})` |
| Choices | `tabs(labels, selectedIndex, handler)`, `select(label, options, selectedIndex, handler)` |
| Drawing | `canvas(shapes, {width, height})` |
| Diagrams | `mermaid(source, {title})`, `svg(markup, {title})` |

All functions above belong to `visual`. Option objects and their fields are optional unless the component needs the value. Chart types are `bar`, `line`, and `area`. The app prints chart fills with an ordered dither in each series' color: bars are full strength at the top and fade toward the baseline, and an area is solid under its line and dithers out to nothing. The value axis steps in round numbers (1, 2, 2.5 or 5 times a power of ten) and extends to the next step above the largest value, so the tallest bar never touches the top. Slider tracks print as a dotted rule ahead of their value. A table column whose cells are all numbers is right-aligned in Obel Mono with tabular digits, so the numbers line up. Each series has a `label`, numeric `values`, and an optional semantic `color`. All series have equal lengths; labels, when supplied, match that length.

The 2D canvas supports `rect`, `circle`, `line`, `polyline`, and `label`. Coordinates refer to the declared canvas width and height, and the host scales the drawing to fit the conversation.

## Styling

Use `ink`, `muted`, `faint`, `accent`, `positive`, `negative`, `warning`, and `series1` through `series6` for colors. Use `caption`, `small`, `body`, `subtitle`, `title`, or `hero` for text sizes. Unsupported style properties and arbitrary color strings fail validation.

Let the app draw buttons, inputs, switches, and choice controls. Arrange controls with the layout components. Prefer gaps around 8–16, restrained headings, clear units, and chart or canvas heights around 220–360. The outer visual inherits the conversation's dark palette.

## Diagrams

Visuals and Markdown replies or documents can render Mermaid and SVG through VorkUI. Bot HTML documents render diagrams inside their document view.

- **Mermaid** source is rendered to SVG by the vendored [Pele](https://pele.run) bundle (`assets/pele.global.js`, MIT) in a warm QuickJS context per worker thread, with links and remote images off and a 3 s budget of its thread's CPU time per call, plus 10 s to load the bundle, so a runaway render is stopped but a busy machine cannot fail a valid diagram. Pele themes its output with CSS variables, which the native SVG renderer does not resolve, so `diagrams.rs` replaces every `var(--…)` with the app's neutral dark palette (or Pele's fallback) and evaluates `color-mix()` before rasterizing. Node surfaces keep Pele's flat `surface` fill, so labels read cleanly, and every label is given an explicit sans family because the renderer does not inherit Pele's `font` shorthand. SVG written by an agent keeps its own colors. An inline diagram's expand button appears only while the pointer is over the drawing or the button has keyboard focus.
- **SVG** must be one static `<svg>` element: scripts, `foreignObject` and `javascript:` are rejected. It is parsed through VorkUI's untrusted path, which resolves `<image>` references only to inline `data:` URIs, nested SVG included, so a drawing never reads files or the network. Its root takes the palette's text colour unless it sets its own, so `currentColor` matches the app's dark palette.
- Both are rasterized at twice their logical size through a VorkUI image asset on the background executor, keyed by kind and source. Until a diagram is drawn, or if it cannot be, Markdown shows its source and a visual shows a short notice. SVG source previews show at most five lines with a bottom fade when more source is hidden; copying still includes the complete source. Hidden appends do not create more transcript rows or repeat syntax highlighting of an unchanged preview.
- VorkUI keeps an asset until it is removed, so `diagrams.rs` bounds retained rasters at an estimated 64 MB. Past that, the least recently drawn diagrams nothing can be showing are released, raster and sprite. A view in a window's latest frame, drawn or replayed from a cached parent, may still be painting what it last drew, so that diagram stays until the view redraws without it or leaves every frame; what is on screen can therefore exceed the budget. A view that left the frame has no cached paint to replay, so a released diagram is rasterized again when it returns.
- In Markdown, a fenced ```mermaid (or `mmd`) or ```svg block, at any nesting, is drawn once it can no longer grow: it has its closing fence, or its list item or quote has ended. A streaming reply therefore does not render every partial diagram.
- Click a rendered SVG or Mermaid diagram, or its expand button, to open the image viewer. It supports zoom buttons, pinch, modifier-scroll, double-click, drag to pan, and the image viewer's keyboard shortcuts. The viewer retains the parsed vector and renders larger rasters as needed, with one render in flight and a 64 MiB pixel cap. Closing releases the viewer's raster and restores focus.
- Bot HTML documents that use the `mermaid` or `language-mermaid` class load Pele inside their sandboxed iframe. Pele uses the document's color variables. Bot HTML also supports inline SVG.

`visual docs` ends with drawing guidance adapted from Cathryn Lavery's [diagram-design](https://github.com/cathrynlavery/diagram-design) skill (MIT): delete before adding, at most 9 nodes, 12 arrows and 2 accent elements, orthogonal connectors, masked short labels, a 4px grid, no shadows or glows, and an accessible SVG title and description. Bot context points at it for diagrams in replies and documents.

## Lifetime and limits

Visual source is saved as a dedicated transcript message, including programs split across storage chunks. Its native row remains outside folded tool activity. A loaded transcript keeps at most eight visual interpreters, discarding the least recently painted views as needed. Reopening a discarded view or restarting the app recreates the program's initial state.

Each interpreter has a 16 MiB memory budget and a 60 ms budget of its thread's CPU time per call, so a runaway script is stopped but a busy machine cannot fail a valid one. Source is limited to 64 KiB, trees to 512 components and 16 nesting levels. Tables, chart series, drawing commands and text have additional validated limits. Invalid or interrupted programs show an error in their own view and can be reset.

Programs run with the visual SDK and JavaScript built-ins. Controls change only their visual's local state. Publication requires an active turn and saves to the calling session.

## Local example

The sample dashboard covers charts, tabs, stats, sliders, switches and tables. Tests run it through the visual interpreter. [Dashboard example](../crates/vorkspace-desktop/fixtures/visuals/visual-dashboard.js)

Use this command to add the example to an isolated development conversation.

```sh
cargo run --manifest-path Cargo.toml --locked -p vorkspace-desktop --profile native-dev -- --dev-data --visual-fixture
```
