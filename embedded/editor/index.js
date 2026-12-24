// Syntax highlighting and folding in the bounded native interpreter.
import { EditorState } from "@codemirror/state";
import { ensureSyntaxTree, foldable, syntaxTree } from "@codemirror/language";
import { highlightTree } from "@lezer/highlight";
import { languageForPath, syntaxTagHighlighter } from "./editorLanguage.js";

globalThis.vorkspaceAnalyze = async (path, source) => {
  const language = await languageForPath(path);
  if (language === null) return JSON.stringify({ tokens: [], folds: [] });
  const state = EditorState.create({ doc: source, extensions: [language] });
  ensureSyntaxTree(state, state.doc.length, Infinity);
  const parsed = state.update({}).state;
  const tokens = [];
  highlightTree(syntaxTree(parsed), syntaxTagHighlighter, (from, to, kind) =>
    tokens.push({ from, to, kind }),
  );
  const folds = [];
  for (let n = 1; n <= parsed.doc.lines; n++) {
    const line = parsed.doc.line(n);
    const range = foldable(parsed, line.from, line.to);
    if (range && parsed.doc.lineAt(range.to).number > n) folds.push(range);
  }
  return JSON.stringify({ folds, tokens });
};
