use std::borrow::Cow;
use vorkui::{AssetSource, Result};

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes = if path.starts_with("mi/") {
            vorkspace_ui::file_icons::svg(path)
        } else {
            icon(path)
        };
        Ok(bytes.map(Cow::Borrowed))
    }
}

macro_rules! glyph {
    ($body:literal) => {
        concat!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24' fill='none' stroke='white' stroke-width='1.6' stroke-linecap='round' stroke-linejoin='round'>",
            $body,
            "</svg>"
        ).as_bytes()
    };
}

fn icon(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "account-user" => include_bytes!("../assets/hugeicons/account-user.svg"),
        "ai-idea" => include_bytes!("../assets/hugeicons/ai-idea.svg"),
        "alert-circle" => include_bytes!("../assets/hugeicons/alert-circle.svg"),
        "annotation-brush-icon" => glyph!(
            "<path d='M14 14 21 5a2 2 0 0 0-3-3l-9 7 5 5Z'/><path d='M10 11c-3-1-5 1-5 4 0 2-1 3-3 4 4 1 8 1 10-2 1-2 0-4-2-6Z'/>"
        ),
        "annotation-save-icon" => {
            glyph!("<path d='M5 3h12l3 3v15H4V3h1Z'/><path d='M8 3v6h8V3M8 21v-8h8v8'/>")
        }
        "arrow-down" => glyph!("<path d='M12 5v14m-6-6 6 6 6-6'/>"),
        "arrow-left" => include_bytes!("../assets/hugeicons/arrow-left.svg"),
        "bot" => include_bytes!("../assets/hugeicons/bot.svg"),
        "bot-island" => glyph!(
            "<rect x='3' y='3' width='18' height='18' rx='5'/><path d='M8 8h8M8 12h5M8 16h8'/>"
        ),
        "case-sensitive" => include_bytes!("../assets/hugeicons/case-sensitive.svg"),
        "chart-square" | "response-metrics" => {
            include_bytes!("../assets/hugeicons/chart-square.svg")
        }
        "chat" => glyph!(
            "<path d='M21 11.5a8.5 8.5 0 0 1-8.5 8.5H4l-1 1v-9.5A8.5 8.5 0 0 1 11.5 3h1A8.5 8.5 0 0 1 21 11.5Z'/><path d='M8 10h8M8 14h5'/>"
        ),
        "chatting" => include_bytes!("../assets/hugeicons/chatting.svg"),
        "check" | "check-hi" => include_bytes!("../assets/hugeicons/check.svg"),
        "check-2" => include_bytes!("../assets/hugeicons/check-2.svg"),
        "check-circle" => include_bytes!("../assets/hugeicons/check-circle.svg"),
        "check-circle-2" => include_bytes!("../assets/hugeicons/check-circle-2.svg"),
        "chevron-down" => include_bytes!("../assets/chevron-down.svg"),
        "chevron-down-hi" => include_bytes!("../assets/hugeicons/chevron-down-hi.svg"),
        "chevron-left" => include_bytes!("../assets/chevron-left.svg"),
        "chevron-right" => include_bytes!("../assets/chevron-right.svg"),
        "chevron-up" => include_bytes!("../assets/hugeicons/chevron-up.svg"),
        "circle-alert" => glyph!("<circle cx='12' cy='12' r='9'/><path d='M12 7v6m0 4h.01'/>"),
        "circle-x" => include_bytes!("../assets/hugeicons/circle-x.svg"),
        "claude.svg" => include_bytes!("../assets/claude.svg"),
        "clock" => include_bytes!("../assets/hugeicons/clock.svg"),
        "close" => include_bytes!("../assets/close.svg"),
        "code" => glyph!("<path d='m8 7-5 5 5 5m8-10 5 5-5 5m-3-14-2 18'/>"),
        "codex.svg" => include_bytes!("../assets/codex.svg"),
        "comment-add" => include_bytes!("../assets/hugeicons/comment-add.svg"),
        "copy" => glyph!(
            "<path d='M14 4H6a2 2 0 0 0-2 2v8'/><rect x='8' y='8' width='12' height='12' rx='2'/>"
        ),
        "external-link" => include_bytes!("../assets/hugeicons/external-link.svg"),
        "eye" => include_bytes!("../assets/hugeicons/eye.svg"),
        "file" => include_bytes!("../assets/hugeicons/file.svg"),
        "file-add" => include_bytes!("../assets/hugeicons/file-add.svg"),
        "filter" => include_bytes!("../assets/filter.svg"),
        "fold-vertical" => include_bytes!("../assets/hugeicons/fold-vertical.svg"),
        "folder" => include_bytes!("../assets/folder.svg"),
        "folder-open" => include_bytes!("../assets/hugeicons/folder-open.svg"),
        "chart-bar" => glyph!("<path d='M3 3v16a2 2 0 0 0 2 2h16M8 16v-5m5 5V4m5 12V8'/>"),
        "calendar-day" => glyph!(
            "<rect x='3' y='5' width='18' height='16' rx='4'/><path d='M7 3v4m10-4v4M3 10h18'/>"
        ),
        "paper-plane" => glyph!("<path d='m3 10 17-6-6 17-3-8-8-3zm8 3 9-9'/>"),
        "gauge" => include_bytes!("../assets/hugeicons/gauge.svg"),
        "ghost" => include_bytes!("../assets/hugeicons/ghost.svg"),
        "grip-vertical" => glyph!(
            "<circle cx='9' cy='5' r='1'/><circle cx='9' cy='12' r='1'/><circle cx='9' cy='19' r='1'/><circle cx='15' cy='5' r='1'/><circle cx='15' cy='12' r='1'/><circle cx='15' cy='19' r='1'/>"
        ),
        "keyboard" => include_bytes!("../assets/hugeicons/keyboard.svg"),
        "message-multiple" => {
            include_bytes!("../assets/hugeicons/message-multiple.svg")
        }
        "message-square" => include_bytes!("../assets/hugeicons/message-square.svg"),
        "minus" => glyph!("<path d='M6 12h12'/>"),
        "more-horizontal" => include_bytes!("../assets/hugeicons/more-horizontal.svg"),
        "omp.svg" => include_bytes!("../assets/omp.svg"),
        "palette" => include_bytes!("../assets/hugeicons/palette.svg"),
        "pencil-edit" | "pencil-edit-02" => include_bytes!("../assets/hugeicons/pencil-edit.svg"),
        "pencil-line" => glyph!("<path d='M12 20h9M16.5 3.5a2.12 2.12 0 0 1 3 3L9 17l-4 1 1-4Z'/>"),
        "pin" => include_bytes!("../assets/hugeicons/pin.svg"),
        "panel-right" => {
            glyph!("<rect x='3' y='4' width='18' height='16' rx='4'/><path d='M15 4v16'/>")
        }
        "pause" => include_bytes!("../assets/hugeicons/pause.svg"),
        "play" => include_bytes!("../assets/hugeicons/play.svg"),
        "plus" => include_bytes!("../assets/plus.svg"),
        "refresh-cw" => include_bytes!("../assets/hugeicons/refresh-cw.svg"),
        "regex" => include_bytes!("../assets/hugeicons/regex.svg"),
        "response-copy" => include_bytes!("../assets/hugeicons/response-copy.svg"),
        "response-handoff" => include_bytes!("../assets/hugeicons/response-handoff.svg"),
        "rotate-ccw" => include_bytes!("../assets/hugeicons/rotate-ccw.svg"),
        "search" => include_bytes!("../assets/search.svg"),
        "search-01" => include_bytes!("../assets/hugeicons/search-01.svg"),
        "microphone" => glyph!(
            "<rect x='8.5' y='2' width='7' height='13' rx='3.5'/><path d='M5 11.5a7 7 0 0 0 14 0M12 18.5V22'/>"
        ),
        "send" => glyph!("<path d='M18 15s-4.42-6-6-6-6 6-6 6' stroke-width='2.25'/>"),
        "settings" => include_bytes!("../assets/settings.svg"),
        "shield-alert" => include_bytes!("../assets/hugeicons/shield-alert.svg"),
        "home" => glyph!(
            "<path d='M3 10.6c0-1.1.4-1.8 1.3-2.5l5.4-4.3c1.5-1.2 3.1-1.2 4.6 0l5.4 4.3c.9.7 1.3 1.4 1.3 2.5V16c0 3.5-1.5 5-5 5H8c-3.5 0-5-1.5-5-5Z'/><path d='M9.5 16.5h5'/>"
        ),
        "sidebar" => include_bytes!("../assets/sidebar.svg"),
        "sliders" => include_bytes!("../assets/hugeicons/sliders.svg"),
        "sparkles" => include_bytes!("../assets/hugeicons/sparkles.svg"),
        "square" => include_bytes!("../assets/hugeicons/square.svg"),
        "square-lock" => include_bytes!("../assets/hugeicons/square-lock.svg"),
        "sticky-note" => include_bytes!("../assets/hugeicons/sticky-note.svg"),
        "thought" => include_bytes!("../assets/hugeicons/ai-idea.svg"),
        "list-todo" => glyph!(
            "<path d='M12 6h9M12 12h9M12 18h9M3 6l1.5 1.5L8 4M3 13.5l1.5 1.5L8 11.5'/><circle cx='5' cy='19' r='1.5'/>"
        ),
        "circle" => glyph!("<circle cx='12' cy='12' r='9'/>"),
        "circle-dot" => glyph!(
            "<circle cx='12' cy='12' r='9'/><circle cx='12' cy='12' r='2.5' fill='currentColor'/>"
        ),
        "circle-dashed" => glyph!("<circle cx='12' cy='12' r='9' stroke-dasharray='3.5 3.6'/>"),
        "terminal" => include_bytes!("../assets/hugeicons/terminal.svg"),
        "tool-branch" => include_bytes!("../assets/tool-branch.svg"),
        "trash" | "delete-02" => include_bytes!("../assets/hugeicons/trash.svg"),
        "wordmark" => include_bytes!("../assets/wordmark.svg"),
        "vorkspace.png" => include_bytes!("../assets/vorkspace.png"),
        "whole-word" => include_bytes!("../assets/hugeicons/whole-word.svg"),
        "window" => glyph!("<rect x='3' y='4' width='18' height='16' rx='3'/><path d='M3 9h18'/>"),
        "wrench" => glyph!(
            "<path d='M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94l-3.76 3.76z'/>"
        ),
        "x" => include_bytes!("../assets/hugeicons/x.svg"),
        "zap" => include_bytes!("../assets/zap.svg"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every name the app asks for by a computed path (pane tabs, task
    /// phases, menu items) must draw; a missing one paints an empty slot.
    #[test]
    fn named_icons_resolve() {
        for name in [
            "sticky-note",
            "zap",
            "check-circle",
            "bot",
            "file",
            "terminal",
            "search",
            "microphone",
            "message-multiple",
            "pencil-line",
            "wrench",
            "minus",
            "x",
        ] {
            assert!(
                Assets.load(name).unwrap().is_some(),
                "icon {name} has no asset"
            );
        }
    }
}
