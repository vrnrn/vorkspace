use super::*;

const LANGS: [(Lang, &str); 16] = [
    (Lang::JavaScript, "a.jsx"),
    (Lang::TypeScript, "a.ts"),
    (Lang::Tsx, "a.tsx"),
    (Lang::Json, "a.json"),
    (Lang::Css, "a.css"),
    (Lang::Html, "a.html"),
    (Lang::Python, "a.py"),
    (Lang::Rust, "a.rs"),
    (Lang::Go, "a.go"),
    (Lang::Bash, "a.sh"),
    (Lang::C, "a.c"),
    (Lang::Cpp, "a.cpp"),
    (Lang::Java, "a.java"),
    (Lang::Yaml, "a.yaml"),
    (Lang::Toml, "a.toml"),
    (Lang::Ruby, "a.rb"),
];

const TSX: &str = r#"import { useState } from "react";
// Counts clicks.
export function Counter({ start }: { start: number }) {
  const [count, setCount] = useState(start);
  const isEven = (n: unknown): n is number => typeof n === "number";
  try {
    load();
  } catch (error: unknown) {
    console.log(`failed ${error}`);
  }
  return <button onClick={() => setCount(count + 1)}>{count}</button>;
}
"#;

fn kind_at<'a>(tokens: &'a [Token], text: &str, needle: &str) -> Option<&'a str> {
    let at = text.find(needle).unwrap();
    tokens
        .iter()
        .find(|t| t.from <= at && at < t.to)
        .map(|t| t.kind.as_ref())
}

#[test]
fn every_grammar_and_highlight_query_loads() {
    for (lang, path) in LANGS {
        assert_eq!(language_for_path(path), Some(lang));
        assert!(grammar(lang).is_some(), "{lang:?} query must compile");
    }
    assert!(
        !supports("a.swift"),
        "other languages keep the QuickJS path"
    );
}

#[test]
fn tsx_tokens_use_the_editor_palette_groups() {
    let analysis = analyze("a.tsx", TSX).unwrap();
    let tokens = &analysis.tokens;
    assert_eq!(
        kind_at(tokens, TSX, "import"),
        Some("var(--syntax-keyword)")
    );
    assert_eq!(
        kind_at(tokens, TSX, "\"react\""),
        Some("var(--syntax-string)")
    );
    assert_eq!(
        kind_at(tokens, TSX, "// Counts"),
        Some("var(--syntax-comment)")
    );
    assert_eq!(
        kind_at(tokens, TSX, "useState(start)"),
        Some("var(--syntax-callable)")
    );
    assert_eq!(kind_at(tokens, TSX, "number }"), Some("var(--syntax-type)"));
    assert_eq!(kind_at(tokens, TSX, "button"), Some("var(--syntax-tag)"));
    assert_eq!(kind_at(tokens, TSX, "1)"), Some("var(--syntax-number)"));
    // Template substitutions are not string-coloured.
    assert_eq!(kind_at(tokens, TSX, "error}`"), None);
    assert!(
        tokens.windows(2).all(|w| w[0].to <= w[1].from),
        "sorted, disjoint"
    );
}

#[test]
fn html_highlights_its_script_and_style_bodies() {
    let html = "<div class=\"a\">\n<script>const x = 1;</script>\n<style>a { color: red; }</style>\n</div>\n";
    let tokens = analyze("a.html", html).unwrap().tokens;
    assert_eq!(kind_at(&tokens, html, "div"), Some("var(--syntax-tag)"));
    assert_eq!(
        kind_at(&tokens, html, "class"),
        Some("var(--syntax-property)")
    );
    assert_eq!(
        kind_at(&tokens, html, "const"),
        Some("var(--syntax-keyword)")
    );
    assert_eq!(
        kind_at(&tokens, html, "color"),
        Some("var(--syntax-property)")
    );
}

#[test]
fn folds_start_on_their_opening_line() {
    let js = "function f() {\n  return [\n    1,\n  ];\n}\n";
    let analysis = analyze("a.js", js).unwrap();
    let ranges: Vec<_> = analysis.folds.iter().map(|f| &js[f.from..f.to]).collect();
    assert_eq!(ranges, ["\n  return [\n    1,\n  ];\n", "\n    1,\n  "]);

    let py = "def f():\n    a = 1\n    return a\nb = 2\n";
    let analysis = analyze("a.py", py).unwrap();
    assert_eq!(analysis.folds.len(), 1);
    assert_eq!(
        &py[analysis.folds[0].from..analysis.folds[0].to],
        "\n    a = 1\n    return a"
    );
}
