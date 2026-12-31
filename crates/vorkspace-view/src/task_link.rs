//! Turn task numbers in Bot replies into local actions during row preparation.
//! The ticket is resolved only on activation, like a link to a file.
use crate::markdown::{MarkdownRow, Part};
use vorkspace_core::work::is_ticket_id;
use vorkspace_model::markdown_model::InlineRun;

vorkui::action_type!(transcript, OpenTicket);
#[derive(Clone, Debug, PartialEq)]
pub struct OpenTicket(pub String);

const PREFIX: &str = "vorkspace://task/";

pub(crate) fn target(url: &str) -> Option<&str> {
    url.strip_prefix(PREFIX).filter(|id| is_ticket_id(id))
}

pub(crate) fn link_references(row: &mut MarkdownRow) {
    if row.quote > 0 {
        return;
    }
    match &mut row.part {
        Part::Text { runs, .. } => link_runs(runs),
        Part::Table { cells, .. } => cells.iter_mut().flatten().for_each(link_runs),
        _ => {}
    }
}

// Restrict matches to standalone references. Leave paths, URLs, branch names,
// inline code, existing links and malformed numbers completely alone.
fn references(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    text.match_indices("T-").filter_map(|(start, _)| {
        let before = text[..start].chars().next_back();
        if before.is_some_and(|c| !c.is_whitespace() && !"([{\"'“‘—–".contains(c)) {
            return None;
        }
        let length = text[start + 2..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let end = start + 2 + length;
        let mut suffix = text[end..].chars();
        if let Some(c) = suffix.next() {
            let punctuation = ",;!)]}\"'”’…—–".contains(c)
                || (matches!(c, '.' | ':' | '?')
                    && suffix
                        .next()
                        .is_none_or(|d| d.is_whitespace() || ")]}\"'”’".contains(d)));
            if !c.is_whitespace() && !punctuation {
                return None;
            }
        }
        is_ticket_id(&text[start..end]).then_some(start..end)
    })
}

fn link_runs(runs: &mut Vec<InlineRun>) {
    let eligible = |r: &InlineRun| {
        !r.style.code && !r.style.math && r.style.link.is_none() && r.text.contains("T-")
    };
    if !runs.iter().any(eligible) {
        return;
    }
    let mut linked = Vec::with_capacity(runs.len());
    for run in std::mem::take(runs) {
        if !eligible(&run) {
            linked.push(run);
            continue;
        }
        let fragment = |text: &str| InlineRun {
            text: text.into(),
            style: run.style.clone(),
        };
        let mut cursor = 0;
        for range in references(&run.text) {
            if cursor < range.start {
                linked.push(fragment(&run.text[cursor..range.start]));
            }
            cursor = range.end;
            let id = &run.text[range];
            let mut link = fragment(id);
            link.style.link = Some(format!("{PREFIX}{id}").into());
            linked.push(link);
        }
        if cursor == 0 {
            linked.push(run);
        } else if cursor < run.text.len() {
            linked.push(fragment(&run.text[cursor..]));
        }
    }
    *runs = linked;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markdown;
    use vorkspace_model::markdown_model::parse_full;

    #[test]
    fn references_require_a_whole_identifier_and_a_local_route() {
        let prose = "See (T-12), T-1: done. “T-3” — T-2. T-17?";
        assert_eq!(
            references(prose).map(|r| &prose[r]).collect::<Vec<_>>(),
            ["T-12", "T-1", "T-3", "T-2", "T-17"]
        );
        for literal in [
            "T-",
            "T-0",
            "T-01",
            "T-+1",
            "T-18446744073709551616",
            "T-9/other",
            "T-5.rs",
            "T-4:15",
            "T-3-branch",
            "T-9a",
            "T-4#x",
            "T-2?url",
            "T-2@host",
            "T-5_",
        ] {
            assert!(references(literal).next().is_none(), "{literal}");
        }
        for path in [
            "xT-4",
            "/T-1",
            "FOOT-4",
            "https://example.org/T-2",
            "branch-T-7",
            "λT-1",
        ] {
            assert!(references(path).next().is_none(), "{path}");
        }
        assert_eq!(target("vorkspace://task/T-8"), Some("T-8"));
        assert_eq!(target("vorkspace://task/T-8/other"), None);
        assert_eq!(target("vorkspace://task/T-0"), None);
        assert_eq!(target("https://example.org/T-8"), None);
    }

    #[test]
    fn linking_preserves_the_rendered_text_style_and_existing_destinations() {
        let input = "**Check T-7 and T-12** before `T-6`. [T-9](https://example.com/)\n\n> T-11";
        let mut links = vec![];
        for block in parse_full(input).blocks {
            for mut row in markdown::rows(&block.block) {
                let text = markdown::row_text(&row);
                link_references(&mut row);
                assert_eq!(text, markdown::row_text(&row));
                if let Part::Text { runs, .. } = row.part {
                    for run in runs {
                        if let Some(url) = run.style.link {
                            links.push((run.text, run.style.bold, url.to_string()));
                        }
                    }
                }
            }
        }
        assert_eq!(
            links,
            [
                ("T-7".into(), true, "vorkspace://task/T-7".into()),
                ("T-12".into(), true, "vorkspace://task/T-12".into()),
                ("T-9".into(), false, "https://example.com/".into()),
            ]
        );
    }
}
