# Native visuals, in plain English

An agent can add an interactive chart, calculator or 2D drawing to a chat. The
app draws its controls and saves the visual's program in the conversation.
Reopening a visual after it unloads starts it from its initial state.

The visual code has limited time and memory and cannot read files, use the
network or start programs. Its time limit counts only the time it spends
running, so a busy Mac cannot make a good visual fail. An invalid visual shows an error inside its own view.
Claude and Codex use the session tools, and omp receives a short command
reference when needed. The app includes a sample dashboard. [Visual API, examples and limits](../visuals.md)

## Diagrams

The app can draw Mermaid flowcharts and SVG images directly in replies and Bot
documents. Mermaid drawings use the app's dark colors. SVG images can define
their own colors. The app keeps recent drawings and redraws an older one when
you revisit it.

Chart bars fade toward the bottom, and chart axes use round steps such as 0,
25, 50, 75 and 100. Tables align columns of numbers on the right to make them
easier to compare.

While an SVG is being written, you see its first five lines of code with a fade showing that more is hidden. The block turns into the picture when ready. Copy still copies all the code. Click a finished SVG or Mermaid diagram, or the expand button that appears when you point at it, to see it larger. Use the zoom buttons or pinch to inspect details, drag to move around, and press Escape to return to the conversation.

Agents also get a short set of drawing rules, borrowed from the diagram-design project: keep diagrams small, highlight only one or two things, use straight right-angle lines, and leave out anything that doesn't help.
