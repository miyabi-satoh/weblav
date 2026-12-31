//! ページの `alert`・`confirm`・`prompt` の窓のうち、OS によらない決まり (窓を出すのは `macos_dialogs`)。

use std::time::{Duration, Instant};

use super::super::TrayLocale;

/// 前の窓に答えてからこの間に次が出たら、続けて出ているとみなし、止められるようにする (Firefox と同じ間)。
const REPEAT_INTERVAL: Duration = Duration::from_secs(3);

/// 窓に収める本文と題の長さ。越えると、答えるボタンが画面の外に出る。
const MESSAGE_LINES: usize = 25;
const MESSAGE_CHARS: usize = 1000;
const TITLE_CHARS: usize = 80;

/// 1つのウィンドウのページに、窓を出させてよいか。
#[derive(Default)]
pub struct Guard {
    answered_at: Option<Instant>,
    suppressed: bool,
    closed: bool,
}

impl Guard {
    /// 窓を出さずに、取り消したものとして答える。
    pub fn refuses(&self) -> bool {
        self.suppressed || self.closed
    }

    /// これ以上出さない選択肢を付けるか。出し続けるページから抜けられるようにするため。
    pub fn offers_suppression(&self, now: Instant) -> bool {
        self.answered_at
            .is_some_and(|at| now.duration_since(at) < REPEAT_INTERVAL)
    }

    pub fn answered(&mut self, now: Instant, suppress: bool) {
        self.answered_at = Some(now);
        self.suppressed |= suppress;
    }

    /// 別のページに移ったか、読み込み直した。
    pub fn page_changed(&mut self) {
        self.answered_at = None;
        self.suppressed = false;
    }

    /// ウィンドウを閉じた。ダウンロードが終わるまで隠れて残る間も、窓を出させない。
    pub fn close(&mut self) {
        self.closed = true;
    }
}

/// どのページが出したか。アプリの言葉と見分けられるように、本文の上に出す (Safari と同じ形)。
pub fn heading(locale: TrayLocale, from: &str) -> String {
    let from = shorten(from, 1, TITLE_CHARS);
    match locale {
        TrayLocale::Ja => format!("「{from}」から:"),
        TrayLocale::En => format!("From “{from}”:"),
    }
}

pub fn message(text: &str) -> String {
    shorten(text, MESSAGE_LINES, MESSAGE_CHARS)
}

fn shorten(text: &str, lines: usize, chars: usize) -> String {
    let mut line = 1;
    for (count, (at, c)) in text.char_indices().enumerate() {
        if c == '\n' {
            line += 1;
        }
        if count == chars || line > lines {
            return format!("{}...", &text[..at]);
        }
    }
    text.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_dialogs_can_be_suppressed_until_the_page_changes() {
        let start = Instant::now();
        let mut guard = Guard::default();
        assert!(!guard.offers_suppression(start));
        guard.answered(start, false);
        assert!(guard.offers_suppression(start + Duration::from_secs(1)));
        assert!(!guard.offers_suppression(start + REPEAT_INTERVAL));
        assert!(!guard.refuses());

        guard.answered(start, true);
        assert!(guard.refuses());
        guard.page_changed();
        assert!(!guard.refuses());
        assert!(!guard.offers_suppression(start));
    }

    #[test]
    fn a_closed_window_never_shows_dialogs_again() {
        let mut guard = Guard::default();
        guard.close();
        guard.page_changed();
        assert!(guard.refuses());
    }

    #[test]
    fn long_messages_are_cut_by_lines_and_characters() {
        assert_eq!(shorten("正解\nです", 2, 10), "正解\nです");
        assert_eq!(shorten("1\n2\n3", 2, 10), "1\n2...");
        assert_eq!(shorten("あいうえ", 1, 3), "あいう...");
        assert_eq!(shorten("あいう", 1, 3), "あいう");
        assert_eq!(message(&"\n".repeat(100)).lines().count(), MESSAGE_LINES);
    }

    #[test]
    fn heading_names_the_page_on_one_line() {
        assert_eq!(heading(TrayLocale::Ja, "クイズ"), "「クイズ」から:");
        assert_eq!(heading(TrayLocale::En, "Quiz\nEvil"), "From “Quiz...”:");
    }
}
