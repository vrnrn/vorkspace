//! Native highlights and folds. Grammar queries are shared across read-only tabs.
use crate::editor_analysis::{Analysis, Fold, Token, TokenKind};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Mutex, OnceLock},
};
use streaming_iterator::StreamingIterator;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor, Tree};
use tree_sitter_language::LanguageFn;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Lang {
    JavaScript,
    TypeScript,
    Tsx,
    Json,
    Css,
    Html,
    Python,
    Rust,
    Go,
    Bash,
    C,
    Cpp,
    Java,
    Yaml,
    Toml,
    Ruby,
}

/// The file → language decision, for the languages that have a Tree-sitter
/// grammar here.
fn language_for_path(path: &str) -> Option<Lang> {
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    let extension = name.rfind('.').map_or("", |at| &name[at..]);
    Some(match extension {
        ".js" | ".jsx" | ".mjs" | ".cjs" => Lang::JavaScript,
        ".ts" | ".mts" | ".cts" => Lang::TypeScript,
        ".tsx" => Lang::Tsx,
        ".json" | ".jsonc" => Lang::Json,
        ".css" => Lang::Css,
        ".html" | ".htm" => Lang::Html,
        ".py" => Lang::Python,
        ".rs" => Lang::Rust,
        ".go" => Lang::Go,
        ".sh" | ".bash" | ".zsh" => Lang::Bash,
        ".c" => Lang::C,
        ".h" | ".cc" | ".cpp" | ".cxx" | ".hh" | ".hpp" | ".hxx" => Lang::Cpp,
        ".java" => Lang::Java,
        ".yaml" | ".yml" => Lang::Yaml,
        ".toml" => Lang::Toml,
        ".rb" | ".rake" => Lang::Ruby,
        _ => match name.as_str() {
            ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" => Lang::Bash,
            "gemfile" | "rakefile" => Lang::Ruby,
            _ => return None,
        },
    })
}

/// Whether `path` is analysed natively; everything else uses QuickJS.
pub fn supports(path: &str) -> bool {
    language_for_path(path).is_some()
}

#[derive(Clone, Copy)]
enum Capture {
    /// Captures that keep the default colour (variables, operators, …) do not
    /// claim their node, so a later, more specific pattern can still colour it.
    Ignore,
    /// Template substitutions and the like: the default colour inside an
    /// otherwise coloured node.
    Reset,
    Color(TokenKind),
}

/// Tree-sitter capture names → the editor's `--syntax-*` groups.
fn capture(name: &str, attribute_is_property: bool) -> Capture {
    let group = |name: &str| name.split('.').next().unwrap_or(name).to_owned();
    Capture::Color(match name {
        "embedded" => return Capture::Reset,
        "boolean" | "constant.builtin" | "variable.builtin" => TokenKind::Keyword,
        "label" => TokenKind::Callable,
        "escape" | "character" => TokenKind::String,
        "constructor" | "namespace" | "module" => TokenKind::Type,
        "tag.error" => TokenKind::Invalid,
        "number" | "float" | "constant.numeric" => TokenKind::Number,
        "text.title" => TokenKind::Heading,
        "string.special.key" => TokenKind::Property,
        _ => match group(name).as_str() {
            "keyword" => TokenKind::Keyword,
            "function" => TokenKind::Callable,
            "string" => TokenKind::String,
            "type" => TokenKind::Type,
            "tag" => TokenKind::Tag,
            "comment" => TokenKind::Comment,
            "property" => TokenKind::Property,
            "attribute" if attribute_is_property => TokenKind::Property,
            "attribute" => TokenKind::Meta,
            _ if name.starts_with("markup.heading") => TokenKind::Heading,
            _ => return Capture::Ignore,
        },
    })
}

struct Grammar {
    language: Language,
    query: Query,
    captures: Vec<Capture>,
    /// Patterns gated on `#is?`/`#is-not?` local-scope predicates. Without a
    /// locals pass they would match everywhere, so they are skipped.
    skipped: Vec<bool>,
}

impl Grammar {
    fn new(lang: Lang) -> Result<Self, String> {
        use tree_sitter_javascript as js;
        let (language, sources, attribute_is_property): (LanguageFn, Vec<&str>, bool) = match lang {
            Lang::JavaScript => (
                js::LANGUAGE,
                vec![js::HIGHLIGHT_QUERY, js::JSX_HIGHLIGHT_QUERY],
                true,
            ),
            Lang::TypeScript => (
                tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
                vec![
                    js::HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ],
                false,
            ),
            Lang::Tsx => (
                tree_sitter_typescript::LANGUAGE_TSX,
                vec![
                    js::HIGHLIGHT_QUERY,
                    js::JSX_HIGHLIGHT_QUERY,
                    tree_sitter_typescript::HIGHLIGHTS_QUERY,
                ],
                true,
            ),
            Lang::Json => (
                tree_sitter_json::LANGUAGE,
                vec![tree_sitter_json::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Css => (
                tree_sitter_css::LANGUAGE,
                vec![tree_sitter_css::HIGHLIGHTS_QUERY],
                true,
            ),
            Lang::Html => (
                tree_sitter_html::LANGUAGE,
                vec![tree_sitter_html::HIGHLIGHTS_QUERY],
                true,
            ),
            Lang::Python => (
                tree_sitter_python::LANGUAGE,
                vec![tree_sitter_python::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Rust => (
                tree_sitter_rust::LANGUAGE,
                vec![tree_sitter_rust::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Go => (
                tree_sitter_go::LANGUAGE,
                vec![tree_sitter_go::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Bash => (
                tree_sitter_bash::LANGUAGE,
                vec![tree_sitter_bash::HIGHLIGHT_QUERY],
                false,
            ),
            Lang::C => (
                tree_sitter_c::LANGUAGE,
                vec![tree_sitter_c::HIGHLIGHT_QUERY],
                false,
            ),
            // The C++ query only adds to C's, as in the grammar's own config.
            Lang::Cpp => (
                tree_sitter_cpp::LANGUAGE,
                vec![
                    tree_sitter_c::HIGHLIGHT_QUERY,
                    tree_sitter_cpp::HIGHLIGHT_QUERY,
                ],
                false,
            ),
            Lang::Java => (
                tree_sitter_java::LANGUAGE,
                vec![tree_sitter_java::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Yaml => (
                tree_sitter_yaml::LANGUAGE,
                vec![tree_sitter_yaml::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Toml => (
                tree_sitter_toml_ng::LANGUAGE,
                vec![tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
                false,
            ),
            Lang::Ruby => (
                tree_sitter_ruby::LANGUAGE,
                vec![tree_sitter_ruby::HIGHLIGHTS_QUERY],
                false,
            ),
        };
        let language = Language::new(language);
        let query =
            Query::new(&language, &sources.join("\n")).map_err(|e| format!("{lang:?}: {e}"))?;
        let captures = query
            .capture_names()
            .iter()
            .map(|name| capture(name, attribute_is_property))
            .collect();
        let skipped = (0..query.pattern_count())
            .map(|ix| !query.property_predicates(ix).is_empty())
            .collect();
        Ok(Self {
            language,
            query,
            captures,
            skipped,
        })
    }
}

/// Queries are compiled once per language and shared by every viewer.
fn grammar(lang: Lang) -> Option<&'static Grammar> {
    static GRAMMARS: OnceLock<Mutex<HashMap<Lang, Option<&'static Grammar>>>> = OnceLock::new();
    let mut grammars = GRAMMARS.get_or_init(Default::default).lock().ok()?;
    *grammars
        .entry(lang)
        .or_insert_with(|| match Grammar::new(lang) {
            Ok(grammar) => Some(Box::leak(Box::new(grammar))),
            Err(error) => {
                eprintln!("vorkspace: syntax grammar failed: {error}");
                None
            }
        })
}

/// Highlights `range` of the tree (clipped to it) as flat, sorted,
/// non-overlapping tokens. Nested captures win over their ancestors, and of
/// several patterns on one node the earliest wins, as in tree-sitter-highlight.
fn highlight(grammar: &Grammar, tree: &Tree, text: &str, range: Range<usize>) -> Vec<Token> {
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    let mut spans: Vec<(usize, usize, usize, Capture)> = Vec::new();
    let mut captures = cursor.captures(&grammar.query, tree.root_node(), text.as_bytes());
    while let Some((found, ix)) = captures.next() {
        if grammar.skipped[found.pattern_index] {
            continue;
        }
        let capture = found.captures[*ix];
        let kind = grammar.captures[capture.index as usize];
        if matches!(kind, Capture::Ignore) {
            continue;
        }
        let node = capture.node;
        if node.start_byte() < node.end_byte() {
            spans.push((
                node.start_byte(),
                node.end_byte(),
                found.pattern_index,
                kind,
            ));
        }
    }
    // Outer nodes first; on identical nodes the earliest pattern first.
    spans.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    spans.dedup_by(|later, first| later.0 == first.0 && later.1 == first.1);

    let mut tokens: Vec<Token> = Vec::new();
    let mut emit = |from: usize, to: usize, kind: Capture| {
        let (from, to) = (from.max(range.start), to.min(range.end));
        let Capture::Color(kind) = kind else { return };
        if from >= to {
            return;
        }
        if let Some(last) = tokens.last_mut()
            && last.to == from
            && last.kind == kind
        {
            last.to = to;
        } else {
            tokens.push(Token { from, to, kind });
        }
    };
    let mut stack: Vec<(usize, Capture)> = Vec::new();
    let mut at = 0;
    for (from, to, _, kind) in spans {
        while let Some(&(end, outer)) = stack.last()
            && end <= from
        {
            emit(at, end, outer);
            at = at.max(end);
            stack.pop();
        }
        if let Some(&(end, outer)) = stack.last() {
            emit(at, from, outer);
            stack.push((to.min(end), kind));
        } else {
            stack.push((to, kind));
        }
        at = at.max(from);
    }
    while let Some((end, outer)) = stack.pop() {
        emit(at, end, outer);
        at = at.max(end);
    }
    tokens
}

/// `<script>` and `<style>` bodies, highlighted with their own grammars.
fn injections(tree: &Tree, text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut parser = Parser::new();
    walk(tree, |node| {
        let lang = match node.kind() {
            "script_element" => Lang::JavaScript,
            "style_element" => Lang::Css,
            _ => return true,
        };
        let mut cursor = node.walk();
        let body = node
            .children(&mut cursor)
            .find(|child| child.kind() == "raw_text");
        if let (Some(body), Some(grammar)) = (body, grammar(lang))
            && parser.set_language(&grammar.language).is_ok()
        {
            let source = &text[body.byte_range()];
            if let Some(inner) = parser.parse(source, None) {
                tokens.extend(
                    highlight(grammar, &inner, source, 0..source.len())
                        .into_iter()
                        .map(|t| Token {
                            from: t.from + body.start_byte(),
                            to: t.to + body.start_byte(),
                            kind: t.kind,
                        }),
                );
            }
        }
        false
    });
    tokens
}

/// Depth-first over the tree; `visit` returns whether to enter the node.
fn walk(tree: &Tree, mut visit: impl FnMut(Node) -> bool) {
    let mut cursor = tree.walk();
    loop {
        if visit(cursor.node()) && cursor.goto_first_child() {
            continue;
        }
        loop {
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// One fold per starting line, from the end of its opening line or bracket to
/// the start of its closer: CodeMirror's `foldable` ranges.
fn folds(tree: &Tree, text: &str) -> Vec<Fold> {
    let mut by_row: HashMap<usize, Fold> = HashMap::new();
    let mut add = |row: usize, from: usize, to: usize| {
        if from < to {
            let fold = by_row.entry(row).or_insert(Fold { from, to });
            if to > fold.to {
                *fold = Fold { from, to };
            }
        }
    };
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |end| at + end);
    walk(tree, |node| {
        let (start, end) = (node.start_position().row, node.end_position().row);
        if start == end {
            return false;
        }
        let mut cursor = node.walk();
        let mut children = node.children(&mut cursor);
        let first = children.next();
        let last = children.last();
        match (first, last) {
            (Some(open), Some(close))
                if !open.is_named()
                    && matches!(
                        (open.kind(), close.kind()),
                        ("{", "}") | ("[", "]") | ("(", ")")
                    ) =>
            {
                if open.end_position().row < close.start_position().row {
                    add(
                        open.start_position().row,
                        open.end_byte(),
                        close.start_byte(),
                    );
                }
            }
            (Some(open), Some(close))
                if open.kind().ends_with("start_tag") && close.kind() == "end_tag" =>
            {
                if open.end_position().row < close.start_position().row {
                    add(
                        open.start_position().row,
                        open.end_byte(),
                        close.start_byte(),
                    );
                }
            }
            // `do … end`, `def … end`, `class … end` and friends.
            (Some(_), Some(close)) if !close.is_named() && close.kind() == "end" => {
                add(start, line_end(node.start_byte()), close.start_byte());
            }
            _ => {}
        }
        // Indented bodies: Python blocks, YAML mappings and sequences.
        match node.kind() {
            "block" if node.prev_sibling().is_some_and(|colon| colon.kind() == ":") => {
                let header = node.prev_sibling().unwrap();
                add(
                    header.start_position().row,
                    header.end_byte(),
                    node.end_byte(),
                );
            }
            "block_mapping_pair" | "block_sequence_item" => {
                add(start, line_end(node.start_byte()), node.end_byte());
            }
            kind if kind.contains("comment") && text[node.byte_range()].starts_with("/*") => {
                add(
                    start,
                    node.start_byte() + 2,
                    node.end_byte().saturating_sub(2),
                );
            }
            _ => {}
        }
        true
    });
    let mut folds: Vec<_> = by_row
        .into_values()
        .filter(|fold| text[fold.from..fold.to].contains('\n'))
        .collect();
    folds.sort_by_key(|fold| fold.from);
    folds
}

/// Parse the current file snapshot without retaining a per-tab parser or tree.
pub fn analyze(path: &str, text: &str) -> Result<Analysis, String> {
    let lang = language_for_path(path).ok_or_else(|| format!("no syntax grammar for {path}"))?;
    let grammar =
        grammar(lang).ok_or_else(|| format!("could not load the syntax grammar for {path}"))?;
    let mut parser = Parser::new();
    parser
        .set_language(&grammar.language)
        .map_err(|error| error.to_string())?;
    let tree = parser
        .parse(text, None)
        .ok_or_else(|| format!("could not parse {path}"))?;
    let mut tokens = highlight(grammar, &tree, text, 0..text.len());
    if lang == Lang::Html {
        tokens.extend(injections(&tree, text));
        tokens.sort_by_key(|token| token.from);
    }
    Ok(Analysis {
        folds: folds(&tree, text),
        tokens,
    })
}

#[cfg(test)]
mod tests;
