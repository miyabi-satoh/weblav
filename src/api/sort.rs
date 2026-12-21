//! 閲覧する一覧の並び順 (→ docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
//!
//! 並べ替えをSQLではなくここで行うのは、「第2回」を「第10回」より前に置くために
//! 数字を数値として比べる必要があるため。1つの一覧は数十件規模なので、
//! 全件をメモリ上で並べ替えてもコストは問題にならない。

use std::cmp::Ordering;

use serde::Deserialize;
use utoipa::IntoParams;

/// 閲覧する一覧の並び順を受けるクエリ。ホーム・グループ・フォルダーで共有する
/// (この3つは `SortOrder` の意味論がすべて同じため)。
#[derive(Debug, Deserialize, IntoParams)]
pub(super) struct SortQuery {
    /// 並び順。`title` (既定、タイトル順)、`new` (新しい順)、`old` (古い順)。
    /// 知らない値は既定として扱う (→ docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
    #[serde(default)]
    pub(super) sort: Option<String>,
}

/// ホーム・グループ・フォルダーの一覧の並び順。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SortOrder {
    /// タイトルの昇順 (既定)。
    #[default]
    Title,
    /// 追加した日時 (フォルダーはファイルの更新日時) の降順。
    New,
    /// 追加した日時 (フォルダーはファイルの更新日時) の昇順。`New` のちょうど逆。
    Old,
}

impl SortOrder {
    /// クエリの値から並び順を決める。知らない値は既定として扱い、422にはしない。
    /// 共有されたリンクを壊さないため (→ docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
    pub(super) fn from_query(value: Option<&str>) -> Self {
        match value {
            Some("new") => Self::New,
            Some("old") => Self::Old,
            _ => Self::Title,
        }
    }
}

/// アーカイブの一覧の並び順。軸ベースの並びが既定な点がホーム/グループ/フォルダーと違うため、
/// `SortOrder` とは別の型にする (→ docs/archive.md「エンドポイント一覧」, docs/ui.md「ホーム・グループ・フォルダー・アーカイブの並び順」)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ArchiveSortOrder {
    /// 軸の並び順 (既定)。
    #[default]
    Axis,
    /// タイトルの昇順。
    Title,
    /// 追加した日時 (スキャンで見つかった日時) の降順。
    New,
    /// 追加した日時 (スキャンで見つかった日時) の昇順。
    Old,
}

impl ArchiveSortOrder {
    /// クエリの値から並び順を決める。知らない値は既定として扱い、422にはしない
    /// (→ docs/archive.md「エンドポイント一覧」、共有されたリンクを壊さないため)。
    pub(super) fn from_query(value: Option<&str>) -> Self {
        match value {
            Some("title") => Self::Title,
            Some("new") => Self::New,
            Some("old") => Self::Old,
            _ => Self::Axis,
        }
    }
}

/// タイトルの比較。英字の大文字小文字は区別せず、数字の並びは数値として比べる。
///
/// 数字は `u64` 等に変換せず、先頭の0を除いた桁数→文字列の順で比べる。
/// 桁数の上限を気にしなくて済み、ファイル名由来の長い数字でも破綻しないため。
pub(super) fn title_cmp(a: &str, b: &str) -> Ordering {
    let left: Vec<char> = super::file_filter::nfc(a).chars().collect();
    let right: Vec<char> = super::file_filter::nfc(b).chars().collect();
    let (mut i, mut j) = (0, 0);

    while i < left.len() && j < right.len() {
        if ascii_digit(left[i]).is_some() && ascii_digit(right[j]).is_some() {
            let (left_digits, next_i) = digit_run(&left, i);
            let (right_digits, next_j) = digit_run(&right, j);
            match compare_digits(left_digits, right_digits) {
                Ordering::Equal => {
                    i = next_i;
                    j = next_j;
                }
                other => return other,
            }
        } else {
            // `to_lowercase` はイテレータを返すので、そのまま順に比べる
            // (全角英字やドイツ語の ß のように1文字が複数文字になる場合があるため)。
            // 片方だけが数字のときも、全角の数字は半角に読み替えてから比べる。数字どうしの比較と
            // 読み替え方が食い違うと、「3 < ま < １ = 1 < 3」のように輪ができて全順序にならず、
            // 並べ替えが panic しうるため。
            match fold_digit(left[i])
                .to_lowercase()
                .cmp(fold_digit(right[j]).to_lowercase())
            {
                Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                other => return other,
            }
        }
    }

    // 片方が尽きたら、残りが短い方を前に置く。
    (left.len() - i).cmp(&(right.len() - j))
}

/// 数字なら、それを半角にしたもの。全角の数字 (`１`) も数として読む。日本語のファイル名に多く、
/// 文字の順で比べると `第１０回` が `第２回` の前に並ぶため。
fn ascii_digit(c: char) -> Option<char> {
    match c {
        '0'..='9' => Some(c),
        '０'..='９' => char::from_u32(c as u32 - '０' as u32 + '0' as u32),
        _ => None,
    }
}

/// 全角の数字を半角に読み替え、それ以外はそのまま返す。
fn fold_digit(c: char) -> char {
    ascii_digit(c).unwrap_or(c)
}

/// `from` から続く数字の並びを、先頭の0を除いて返す。第2要素は数字の次の位置。
fn digit_run(chars: &[char], from: usize) -> (&[char], usize) {
    let mut end = from;
    while end < chars.len() && ascii_digit(chars[end]).is_some() {
        end += 1;
    }
    let mut start = from;
    // 全部が0なら最後の1桁を残す ("000" と "0" を同じ値として扱うため)。
    while start + 1 < end && ascii_digit(chars[start]) == Some('0') {
        start += 1;
    }
    (&chars[start..end], end)
}

/// 先頭の0を除いた数字同士を比べる。桁数が多い方が大きく、同じ桁数なら半角にした文字の順。
fn compare_digits(a: &[char], b: &[char]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| {
        a.iter()
            .map(|&c| ascii_digit(c))
            .cmp(b.iter().map(|&c| ascii_digit(c)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorted(mut titles: Vec<&str>) -> Vec<&str> {
        titles.sort_by(|a, b| title_cmp(a, b));
        titles
    }

    #[test]
    fn decomposed_kana_sorts_like_composed_kana() {
        assert_eq!(title_cmp("テ\u{3099}ータ", "テスト"), Ordering::Greater);
        assert_eq!(
            title_cmp("カ\u{3099}イト\u{3099}", "カメラ"),
            Ordering::Greater
        );
    }

    #[test]
    fn full_width_digits_are_compared_as_numbers() {
        assert_eq!(
            sorted(vec!["第１０回", "第２回", "第１回"]),
            vec!["第１回", "第２回", "第１０回"]
        );
        assert_eq!(title_cmp("第２回", "第2回"), Ordering::Equal);
        assert_eq!(sorted(vec!["0010", "009"]), vec!["009", "0010"]);
        assert_eq!(title_cmp("０００", "0"), Ordering::Equal);
        assert_eq!(sorted(vec!["第１０回", "第2回"]), vec!["第2回", "第１０回"]);
    }

    #[test]
    fn from_query_falls_back_to_the_default() {
        assert_eq!(SortOrder::from_query(Some("new")), SortOrder::New);
        assert_eq!(SortOrder::from_query(Some("old")), SortOrder::Old);
        assert_eq!(SortOrder::from_query(Some("title")), SortOrder::Title);
        // 知らない値・空・未指定はすべて既定。
        assert_eq!(SortOrder::from_query(Some("updated")), SortOrder::Title);
        assert_eq!(SortOrder::from_query(Some("")), SortOrder::Title);
        assert_eq!(SortOrder::from_query(None), SortOrder::Title);
    }

    #[test]
    fn archive_sort_order_from_query_falls_back_to_axis() {
        assert_eq!(
            ArchiveSortOrder::from_query(Some("title")),
            ArchiveSortOrder::Title
        );
        assert_eq!(
            ArchiveSortOrder::from_query(Some("old")),
            ArchiveSortOrder::Old
        );
        assert_eq!(
            ArchiveSortOrder::from_query(Some("new")),
            ArchiveSortOrder::New
        );
        // 知らない値・空・未指定はすべて既定 (軸ベース)。
        assert_eq!(
            ArchiveSortOrder::from_query(Some("axis")),
            ArchiveSortOrder::Axis
        );
        assert_eq!(
            ArchiveSortOrder::from_query(Some("")),
            ArchiveSortOrder::Axis
        );
        assert_eq!(ArchiveSortOrder::from_query(None), ArchiveSortOrder::Axis);
    }

    #[test]
    fn title_cmp_compares_digits_as_numbers() {
        assert_eq!(
            sorted(vec!["第10回", "第2回", "第1回"]),
            vec!["第1回", "第2回", "第10回"]
        );
        // 数字が途中で終わる場合も、そこまでの数値で決まる。
        assert_eq!(sorted(vec!["a100", "a9"]), vec!["a9", "a100"]);
        // 先頭の0は値に影響しない。続きの文字で決まる。
        assert_eq!(sorted(vec!["007b", "7a"]), vec!["7a", "007b"]);
        assert_eq!(title_cmp("0", "000"), Ordering::Equal);
    }

    #[test]
    fn title_cmp_ignores_letter_case() {
        assert_eq!(title_cmp("Eiken", "eiken"), Ordering::Equal);
        assert_eq!(sorted(vec!["banana", "Apple"]), vec!["Apple", "banana"]);
        // 全角の英字も畳む。
        assert_eq!(title_cmp("ＡＢＣ", "ａｂｃ"), Ordering::Equal);
    }

    #[test]
    fn title_cmp_sorts_full_width_digits_like_half_width_ones_against_other_characters() {
        // 全角の数字で始まる名前も、半角の数字と同じく仮名より前に並ぶ。
        assert_eq!(
            sorted(vec!["まとめ", "１学期", "3学期", "２学期"]),
            vec!["１学期", "２学期", "3学期", "まとめ"]
        );
    }

    #[test]
    fn title_cmp_is_a_total_order_over_mixed_digits_and_kana() {
        let titles = [
            "１学期",
            "２学期",
            "3学期",
            "まとめ",
            "1学期",
            "10",
            "１０",
            "a",
            "A",
            "Ｂ",
            "",
            "0",
            "000",
            "第１回",
            "第2回",
            "第10回",
            "ア",
            "あ",
            "_",
            " ",
            "９９",
            "100",
            "z9",
            "Z１０",
        ];
        for a in titles {
            assert_eq!(title_cmp(a, a), Ordering::Equal, "{a}");
            for b in titles {
                assert_eq!(title_cmp(a, b), title_cmp(b, a).reverse(), "{a} {b}");
                for c in titles {
                    if title_cmp(a, b) != Ordering::Greater && title_cmp(b, c) != Ordering::Greater
                    {
                        assert_ne!(title_cmp(a, c), Ordering::Greater, "{a} {b} {c}");
                    }
                }
            }
        }
        // 21 件を超えると並べ替えの実装が変わるので、その長さでも落ちずに並ぶことを見る。
        let mut many: Vec<&str> = titles
            .iter()
            .cycle()
            .take(titles.len() * 3)
            .copied()
            .collect();
        many.sort_by(|a, b| title_cmp(a, b));
        assert!(
            many.windows(2)
                .all(|w| title_cmp(w[0], w[1]) != Ordering::Greater)
        );
    }

    #[test]
    fn title_cmp_puts_a_prefix_first() {
        assert_eq!(
            sorted(vec!["英検 過去問", "英検"]),
            vec!["英検", "英検 過去問"]
        );
        assert_eq!(title_cmp("", ""), Ordering::Equal);
        assert_eq!(title_cmp("", "a"), Ordering::Less);
    }
}
