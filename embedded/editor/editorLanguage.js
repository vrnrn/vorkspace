import { StreamLanguage } from "@codemirror/language";
import { tagHighlighter, tags } from "@lezer/highlight";
import { basename } from "./path.js";
const HIGHLIGHT_TAGS = {
  keyword: [
    tags.keyword,
    tags.controlKeyword,
    tags.definitionKeyword,
    tags.moduleKeyword,
    tags.operatorKeyword,
    tags.modifier,
    tags.self,
    tags.bool,
    tags.null,
    tags.atom,
    tags.unit,
  ],
  callable: [
    tags.function(tags.variableName),
    tags.function(tags.propertyName),
    tags.labelName,
    tags.macroName,
  ],
  string: [
    tags.string,
    tags.docString,
    tags.character,
    tags.attributeValue,
    tags.special(tags.string),
    tags.regexp,
    tags.escape,
  ],
  type: [
    tags.typeName,
    tags.className,
    tags.namespace,
    tags.standard(tags.typeName),
  ],
  tag: [tags.tagName],
  number: [tags.number, tags.integer, tags.float],
  comment: [tags.comment, tags.lineComment, tags.blockComment, tags.docComment],
  property: [tags.propertyName, tags.attributeName],
  meta: [tags.meta, tags.processingInstruction, tags.annotation],
  heading: [
    tags.heading,
    tags.heading1,
    tags.heading2,
    tags.heading3,
    tags.heading4,
    tags.heading5,
    tags.heading6,
  ],
};
// Colors are assigned by the native theme after tokenization.
const HIGHLIGHT_PALETTE = {
  keyword: "var(--syntax-keyword)",
  heading: "var(--color-markdown-heading)",
  callable: "var(--syntax-callable)",
  string: "var(--syntax-string)",
  type: "var(--syntax-type)",
  tag: "var(--syntax-tag)",
  number: "var(--syntax-number)",
  comment: "var(--syntax-comment)",
  property: "var(--syntax-property)",
  meta: "var(--syntax-meta)",
  invalid: "var(--syntax-invalid)",
};
const HIGHLIGHT_GROUPS = Object.entries(HIGHLIGHT_TAGS);
/** Same tag → color map as the editor, for highlighting outside CodeMirror. */
export const syntaxTagHighlighter = tagHighlighter([
  ...HIGHLIGHT_GROUPS.map(([group, tag]) => ({
    tag,
    class: HIGHLIGHT_PALETTE[group],
  })),
  { tag: tags.invalid, class: HIGHLIGHT_PALETTE.invalid },
]);
function legacyLanguage(parser) {
  return StreamLanguage.define(parser);
}
export async function languageForPath(path) {
  const name = basename(path).toLowerCase();
  const extension = name.includes(".") ? name.slice(name.lastIndexOf(".")) : "";
  if ([".scss", ".sass"].includes(extension)) {
    const { sass } = await import("@codemirror/lang-sass");
    return sass({ indented: extension === ".sass" });
  }
  if (extension === ".less") {
    const { less } = await import("@codemirror/lang-less");
    return less();
  }
  if (extension === ".vue") {
    const { vue } = await import("@codemirror/lang-vue");
    return vue();
  }
  if (extension === ".svelte") {
    const { svelte } = await import("@replit/codemirror-lang-svelte");
    return svelte();
  }
  if ([".md", ".mdx", ".markdown"].includes(extension)) {
    const { markdown } = await import("@codemirror/lang-markdown");
    return markdown();
  }
  if ([".php", ".phtml"].includes(extension)) {
    const { php } = await import("@codemirror/lang-php");
    return php();
  }
  if (extension === ".sql") {
    const { sql } = await import("@codemirror/lang-sql");
    return sql();
  }
  if ([".xml", ".svg"].includes(extension)) {
    const { xml } = await import("@codemirror/lang-xml");
    return xml();
  }
  if (extension === ".cs") {
    const { csharp } = await import("@codemirror/legacy-modes/mode/clike");
    return legacyLanguage(csharp);
  }
  if (extension === ".dart") {
    const { dart } = await import("@codemirror/legacy-modes/mode/clike");
    return legacyLanguage(dart);
  }
  if (extension === ".swift") {
    const { swift } = await import("@codemirror/legacy-modes/mode/swift");
    return legacyLanguage(swift);
  }
  if ([".kt", ".kts"].includes(extension)) {
    const { kotlin } = await import("@codemirror/legacy-modes/mode/clike");
    return legacyLanguage(kotlin);
  }
  if (name === ".env" || name.startsWith(".env.")) {
    const { properties } =
      await import("@codemirror/legacy-modes/mode/properties");
    // Keys come out as "def", which the palette leaves uncolored and the
    // built-in token table won't let us remap; rename them. Values stay plain.
    return legacyLanguage({
      ...properties,
      token: (stream, state) => {
        const style = properties.token(stream, state);
        return style === "def" ? "envKey" : style;
      },
      tokenTable: { envKey: tags.labelName },
    });
  }
  if ([".scala", ".sc"].includes(extension)) {
    const { scala } = await import("@codemirror/legacy-modes/mode/clike");
    return legacyLanguage(scala);
  }
  if (extension === ".lua") {
    const { lua } = await import("@codemirror/legacy-modes/mode/lua");
    return legacyLanguage(lua);
  }
  if (extension === ".r") {
    const { r } = await import("@codemirror/legacy-modes/mode/r");
    return legacyLanguage(r);
  }
  if ([".pl", ".pm"].includes(extension)) {
    const { perl } = await import("@codemirror/legacy-modes/mode/perl");
    return legacyLanguage(perl);
  }
  if ([".ps1", ".psd1", ".psm1"].includes(extension)) {
    const { powerShell } =
      await import("@codemirror/legacy-modes/mode/powershell");
    return legacyLanguage(powerShell);
  }
  if ([".m", ".mm"].includes(extension)) {
    const { objectiveC, objectiveCpp } =
      await import("@codemirror/legacy-modes/mode/clike");
    return legacyLanguage(extension === ".mm" ? objectiveCpp : objectiveC);
  }
  if (extension === ".proto") {
    const { protobuf } = await import("@codemirror/legacy-modes/mode/protobuf");
    return legacyLanguage(protobuf);
  }
  if (name === "dockerfile" || name.startsWith("dockerfile.")) {
    const { dockerFile } =
      await import("@codemirror/legacy-modes/mode/dockerfile");
    return legacyLanguage(dockerFile);
  }
  return null;
}
