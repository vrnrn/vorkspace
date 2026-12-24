import assert from "node:assert/strict";
import vm from "node:vm";
import { build } from "esbuild";

export async function verifyPhp(options, here, analyzer) {
  const bundled = await build({
    ...options,
    entryPoints: undefined,
    outfile: undefined,
    stdin: {
      contents:
        'import { parser } from "@lezer/php"; globalThis.phpParser = parser;',
      resolveDir: here,
    },
    write: false,
  });
  const sandbox = vm.createContext({});
  vm.runInContext(bundled.outputFiles[0].text, sandbox);
  for (const label of ["DOC7", "DOC8", "DOC9", "'DOC8'"]) {
    const end = label.replaceAll("'", "");
    const source = `<?php\n$text = <<<${label}\n${end}more\nbody marker\n${end};\necho $text;\n`;
    const tree = sandbox.phpParser.parse(source);
    const heredocs = [];
    tree.iterate({
      enter(node) {
        assert.equal(node.type.isError, false, `${label} ${tree}`);
        if (node.name === "HeredocString") heredocs.push([node.from, node.to]);
      },
    });
    assert.equal(heredocs.length, 1, label);
    assert.ok(heredocs[0][0] < source.indexOf("body marker"));
    assert.ok(heredocs[0][1] > source.indexOf("body marker") + 11);
    const result = JSON.parse(
      await analyzer.vorkspaceAnalyze("probe.php", source),
    );
    assert.ok(
      result.tokens.some(
        (token) =>
          token.kind === "var(--syntax-string)" &&
          token.from <= source.indexOf("body marker") &&
          token.to >= source.indexOf("body marker") + 11,
      ),
      `${label} body is highlighted as a string`,
    );
  }
  for (const [escape, expected] of [
    ["\\x77", "\\x77"],
    ["\\x89", "\\x89"],
    ["\\u{77}", "\\u{77}"],
    ["\\u{89}", "\\u{89}"],
    ["\\7777", "\\777"],
    ["\\89", null],
    ["\\u{}", null],
  ]) {
    const source = `<?php\necho "${escape}";\n`;
    const tree = sandbox.phpParser.parse(source);
    let escapes = 0;
    tree.iterate({
      enter(node) {
        assert.equal(node.type.isError, false, `${escape} ${tree}`);
        if (node.name === "EscapeSequence") {
          assert.equal(source.slice(node.from, node.to), expected);
          escapes++;
        }
      },
    });
    assert.equal(escapes, Number(expected !== null), escape);
  }
  console.log(
    "Native PHP parser accepts decimal heredoc labels and hexadecimal escapes",
  );
}
