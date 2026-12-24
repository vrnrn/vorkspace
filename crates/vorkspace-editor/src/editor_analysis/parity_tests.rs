use super::*;

#[test]
fn find_preserves_unicode_word_boundaries_and_regex() {
    let source = "🙂 café CAFE caféine\nCAFÉ";
    let found = search(source, "café", false, true, false).unwrap();
    assert_eq!(found.matches.len(), 2);
    assert_eq!(&source[found.matches[0].from..found.matches[0].to], "café");
    assert_eq!(&source[found.matches[1].from..found.matches[1].to], "CAFÉ");
    let found = search(source, "(caf)(é)", false, true, true).unwrap();
    assert_eq!(found.matches.len(), 2);
    assert!(search(source, "[", false, false, true).unwrap().invalid);
    assert!(
        search(source, "^", false, false, true)
            .unwrap()
            .matches
            .is_empty()
    );
}

#[test]
fn fallback_grammars_highlight_and_fold_the_source() {
    let source = "<element>\n  <child>🙂</child>\n</element>";
    let analysis = analyze("a.xml", source).unwrap();
    assert!(!analysis.folds.is_empty());
    assert!(
        analysis
            .folds
            .iter()
            .all(|f| source.is_char_boundary(f.from) && source.is_char_boundary(f.to))
    );
    assert!(
        !analyze("a.md", "# Heading\n\nparagraph\n\n## Next\ntext")
            .unwrap()
            .folds
            .is_empty()
    );
}
#[test]
fn tokens_and_folds_cover_files_past_the_initial_parse_viewport() {
    let source = "<section>\n  <child/>\n</section>\n".repeat(200);
    let analysis = analyze("a.xml", &source).unwrap();
    let last = analysis.tokens.iter().map(|t| t.to).max().unwrap();
    assert!(
        last > source.len() - 20,
        "tokens stop at {last} of {}",
        source.len()
    );
    assert_eq!(analysis.folds.len(), 200);
}
#[test]
fn large_tsx_analysis_highlights_the_end_of_the_file() {
    let source = &(0..300).map(|i| format!("export function Component{i}() {{\n  return (\n    <div title=\"example\">\n      {{true ? <span>hello</span> : null}}\n    </div>\n  );\n}}\n")).collect::<String>();
    let analysis = crate::editor_syntax::analyze("App.tsx", source).unwrap();
    let last = analysis
        .tokens
        .iter()
        .map(|token| token.to)
        .max()
        .unwrap_or(0);
    assert!(
        last > source.len() - 1_024,
        "highlighting stops at {last} of {} bytes",
        source.len()
    );
    assert!(
        analysis
            .tokens
            .iter()
            .all(|token| source.is_char_boundary(token.from) && source.is_char_boundary(token.to))
    );
    assert!(
        analysis
            .folds
            .iter()
            .any(|fold| fold.to > source.len() - 1_024)
    );
}
#[test]
fn analysis_past_its_budget_reports_the_overrun() {
    let error = analyze_within("a.md", "# Heading\n", Duration::ZERO).unwrap_err();
    assert_eq!(error, "analysis exceeded its 0ns budget");
}
#[test]
fn analysis_budget_is_not_charged_for_time_off_the_cpu() {
    let before = thread_cpu_time();
    std::thread::sleep(Duration::from_millis(50));
    assert!(thread_cpu_time() - before < Duration::from_millis(50));
}
