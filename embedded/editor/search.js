// Search uses the CodeMirror queries and UTF-16 source positions.
import { EditorState } from "@codemirror/state";
import { SearchQuery } from "@codemirror/search";

globalThis.vorkspaceSearch = (
  source,
  query,
  caseSensitive,
  wholeWord,
  regexp,
) => {
  const state = EditorState.create({ doc: source });
  const search = new SearchQuery({
    search: query,
    caseSensitive,
    wholeWord,
    regexp,
    literal: true,
  });
  if (!search.valid) return JSON.stringify({ matches: [], invalid: !!query });
  const cursor = search.getCursor(state);
  const matches = [];
  while (!cursor.next().done) {
    const { from, to } = cursor.value;
    if (to > from) matches.push({ from, to });
  }
  return JSON.stringify({ matches, invalid: false });
};
