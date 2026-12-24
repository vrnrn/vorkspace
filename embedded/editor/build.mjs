import { build } from "esbuild";
import { readFile, writeFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import path from "node:path";
import vm from "node:vm";
import { verifyPhp } from "./verify.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");
const asset = path.join(
  root,
  "crates/vorkspace-editor/assets/native-editor.js",
);
const options = {
  absWorkingDir: here,
  entryPoints: ["index.js"],
  outfile: asset,
  bundle: true,
  format: "iife",
  platform: "neutral",
  target: "es2020",
  minify: true,
  nodePaths: [path.join(here, "node_modules")],
  plugins: [
    {
      name: "native-paths",
      setup(build) {
        // Keep all editor extensions on this bundle's package instances.
        build.onResolve(
          { filter: /^@(codemirror|lezer|replit)\// },
          (args) => ({ path: fileURLToPath(import.meta.resolve(args.path)) }),
        );
        build.onLoad(
          { filter: /[/\\]@lezer[/\\]php[/\\]dist[/\\]index\.js$/ },
          async ({ path }) => {
            let contents = await readFile(path, "utf8");
            // Correct token boundaries and heredoc highlighting in
            // @lezer/php 1.0.6. Octal escapes consume at most three 0–7 digits.
            for (const [source, corrected] of [
              [
                "ch >= 48 && ch <= 55 || ch >= 97",
                "ch >= 48 && ch <= 57 || ch >= 97",
              ],
              [
                "input.next >= 48 && input.next <= 55) /* 0-9 */",
                "input.next >= 48 && input.next <= 57) /* 0-9 */",
              ],
              [
                "while (size < 5 && (next = input.peek(size))",
                "while (size < 4 && (next = input.peek(size))",
              ],
              [
                "return size == 2 ? 0 : size + 1",
                "return size == 3 ? 0 : size + 1",
              ],
              [
                "if (match) return input.acceptToken(HeredocString)",
                "if (match && !isIdentifierStart(input.next) && !(input.next >= 48 && input.next <= 57)) return input.acceptToken(HeredocString)",
              ],
              ["String: tags.string,", '"String HeredocString": tags.string,'],
            ]) {
              if (
                !contents.includes(source) ||
                contents.indexOf(source) !== contents.lastIndexOf(source)
              )
                throw new Error(
                  "Revisit PHP digit correction for the installed parser",
                );
              contents = contents.replace(source, corrected);
            }
            return { contents, loader: "js" };
          },
        );
      },
    },
  ],
};
await build(options);
const searchAsset = asset.replace("native-editor.js", "native-search.js");
await build({
  ...options,
  entryPoints: ["search.js"],
  outfile: searchAsset,
});
// No DOM, Node or external services are available in the native interpreter.
const sandbox = vm.createContext({});
vm.runInContext(await readFile(asset, "utf8"), sandbox);
const largeSource = [
  "<cards>",
  ...Array.from(
    { length: 300 },
    (_, i) => `<card title="example-${i}">\n  <body>hello</body>\n</card>`,
  ),
  "</cards>",
].join("\n");
const largeAnalysis = JSON.parse(
  await sandbox.vorkspaceAnalyze("cards.xml", largeSource),
);
if (
  !largeAnalysis.tokens.some((token) => token.to > largeSource.length - 1024) ||
  !largeAnalysis.folds.some((fold) => fold.to > largeSource.length - 1024)
)
  throw new Error("Analysis stops before the end of cards.xml");
const searcher = vm.createContext({});
vm.runInContext(await readFile(searchAsset, "utf8"), searcher);
const search = JSON.parse(
  searcher.vorkspaceSearch("hello HELLO", "(hello)", false, false, true),
);
if (search.matches.length !== 2 || search.matches[1].from !== 6)
  throw new Error("Search smoke check failed");
await verifyPhp(options, here, sandbox);
const { packages } = JSON.parse(await readFile(path.join(here, "package-lock.json"), "utf8"));
const runtimePackages = Object.keys(packages).filter((id) =>
  /^node_modules\/(?:@(codemirror|lezer|replit)\/|crelt$|style-mod$|w3c-keyname$)/.test(id)
).sort();
const notices = await Promise.all(runtimePackages.map(async (id) => {
  const folder = path.join(here, id);
  const pkg = JSON.parse(await readFile(path.join(folder, "package.json"), "utf8"));
  return `${pkg.name} ${pkg.version}
${await readFile(path.join(folder, "LICENSE"), "utf8")}`;
}));
await writeFile(asset.replace(/\.js$/, ".LICENSE.txt"), notices.join("\n\n"));
console.log(
  `Built ${path.relative(root, asset)} (${(await readFile(asset)).length} bytes)`,
);
