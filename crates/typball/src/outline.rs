//! アウトライン (見出し一覧)
//!
//! 左ペインに表示する見出しを種別ごとに抜き出す。Typst は構文木の `Heading` ノード、
//! Markdown は行頭の `#`。行番号はエディタで飛ぶために 0 始まりで持つ。

use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::filetype::FileType;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineItem {
    /// 1 = 最上位
    pub level: usize,
    pub text: String,
    /// 0 始まりの行番号
    pub line: usize,
}

impl OutlineItem {
    /// リストに出す 1 行 (階層をインデントで表す)
    pub fn label(&self) -> String {
        format!(
            "{}{}",
            "    ".repeat(self.level.saturating_sub(1)),
            self.text
        )
    }
}

/// リストに出す行の一覧。`tree` なら罫線 (├ │ └) で親子を表し、そうでなければ字下げで表す
pub fn labels(items: &[OutlineItem], tree: bool) -> Vec<String> {
    if !tree {
        return items.iter().map(OutlineItem::label).collect();
    }
    // 見出しの深さ (0 = 最上位)。`#` の次に `###` のように段が飛んでも、1 段深いだけにする
    let mut stack: Vec<usize> = Vec::new();
    let depths: Vec<usize> = items
        .iter()
        .map(|it| {
            while stack.last().is_some_and(|top| *top >= it.level) {
                stack.pop();
            }
            stack.push(it.level);
            stack.len() - 1
        })
        .collect();
    // 後ろから数えて、各深さに「この後にまだ兄弟がいるか」を持つ。`open[d]` は、今の位置より後ろに
    // 深さ d の見出しが、それより浅い見出しを挟まずに続くか
    let mut open: Vec<bool> = Vec::new();
    let mut out = vec![String::new(); items.len()];
    for (i, &depth) in depths.iter().enumerate().rev() {
        open.resize(depth + 1, false);
        let mut label = String::new();
        for d in 1..depth {
            label.push_str(if open[d] { TREE_PIPE } else { TREE_BLANK });
        }
        if depth > 0 {
            label.push_str(if open[depth] { TREE_TEE } else { TREE_LAST });
        }
        label.push_str(&items[i].text);
        out[i] = label;
        open[depth] = true;
    }
    out
}

/// 罫線の部品。どれも同じ幅になるように、罫線 (日本語のフォントでは全角) の後ろに半角の空白を置き、
/// 罫線の無い段は全角の空白 + 半角の空白にする
const TREE_PIPE: &str = "│ ";
const TREE_TEE: &str = "├ ";
const TREE_LAST: &str = "└ ";
const TREE_BLANK: &str = "\u{3000} ";

/// 一覧の書き換え方: 位置 `start` から古い見出し `old_len` 個を、新しい見出し `new_len` 個に替える
#[derive(Debug, PartialEq, Eq)]
pub struct Patch {
    pub start: usize,
    pub old_len: usize,
    pub new_len: usize,
}

/// これより多くの見出しが変わるときは、一覧を入れ直す
const PATCH_MAX: usize = 64;

/// リストの行 ([`labels`]) の一覧 `old` を `new` にする書き換え (同じ行は、前後から数えて除く)。
/// 変わる数が多すぎるときは None (入れ直した方が速い)。行番号だけの違いは行に出ないので数えない
pub fn patch(old: &[String], new: &[String]) -> Option<Patch> {
    let same = |(a, b): &(&String, &String)| a == b;
    let prefix = old.iter().zip(new).take_while(same).count();
    let rest = old.len().min(new.len()) - prefix;
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(rest)
        .take_while(same)
        .count();
    let patch = Patch {
        start: prefix,
        old_len: old.len() - prefix - suffix,
        new_len: new.len() - prefix - suffix,
    };
    (patch.old_len + patch.new_len <= PATCH_MAX).then_some(patch)
}

/// `typst` は、Typst の文書で `text` を解析した構文木が手元にあれば渡す (無ければここで解析する)
pub fn outline(text: &str, filetype: FileType, typst: Option<&SyntaxNode>) -> Vec<OutlineItem> {
    match filetype {
        FileType::Typ => match typst {
            Some(root) => typst_outline_of(root, text),
            None => typst_outline(text),
        },
        FileType::Md => markdown_outline(text),
        FileType::Txt | FileType::Tbdg => Vec::new(),
    }
}

fn typst_outline(text: &str) -> Vec<OutlineItem> {
    typst_outline_of(&typst_syntax::parse(text), text)
}

/// 解析済みの構文木 (`text` を解析したもの) から Typst の見出しを抜き出す。色分けと同じ構文木を
/// 使い回すためのもの (解析は文書の大きさに比例して時間がかかるので、変更のたびに 2 回やらない)
pub fn typst_outline_of(root: &SyntaxNode, text: &str) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    collect_headings(root, 0, text, &mut Lines::default(), &mut out);
    out
}

/// 行番号を、前に数えた位置の続きから数える。見出しは文書の前から順に見つかるので、見出しごとに
/// 先頭から数え直さない (数え直すと、見出しの数 × 文書の大きさの時間がかかる)
#[derive(Default)]
struct Lines {
    offset: usize,
    line: usize,
}

impl Lines {
    /// バイトオフセットが属する 0 始まりの行番号
    fn line_of(&mut self, text: &str, offset: usize) -> usize {
        let offset = offset.min(text.len());
        if offset < self.offset {
            // 前へは戻らないはずだが、戻ったら数え直す
            *self = Self::default();
        }
        self.line += text.as_bytes()[self.offset..offset]
            .iter()
            .filter(|b| **b == b'\n')
            .count();
        self.offset = offset;
        self.line
    }
}

/// 見出しを文書の前から順に集める。`offset` は `node` の先頭のバイトオフセット。
///
/// 変更のたびに呼ぶので、構文木の全部の節は通らない:
/// - 節ごとに親をたどれる形 (`LinkedNode`) にはしない。位置は子の長さを足していけば分かる
/// - 見出しの印 `=` を含まない節の中には見出しが無いので、入らない (本文の段落はここで飛ばせる)
fn collect_headings(
    node: &SyntaxNode,
    offset: usize,
    text: &str,
    lines: &mut Lines,
    out: &mut Vec<OutlineItem>,
) {
    let end = (offset + node.len()).min(text.len());
    if node.children().len() == 0 || !text.as_bytes()[offset.min(end)..end].contains(&b'=') {
        return;
    }
    if node.kind() == SyntaxKind::Heading {
        let marker_len = node
            .children()
            .find(|c| c.kind() == SyntaxKind::HeadingMarker)
            .map(|m| m.len())
            .unwrap_or(1);
        let body = &text[offset.min(end)..end];
        let title = body[marker_len.min(body.len())..].trim().to_string();
        out.push(OutlineItem {
            level: marker_len.max(1),
            text: title,
            line: lines.line_of(text, offset),
        });
        return;
    }
    let mut child_offset = offset;
    for child in node.children() {
        collect_headings(child, child_offset, text, lines, out);
        child_offset += child.len();
    }
}

fn markdown_outline(text: &str) -> Vec<OutlineItem> {
    // Hugo の `{{< highlight >}}` … `{{< /highlight >}}` はコードの囲みとして読む (中の `# コメント` を
    // 見出しにしない)。同じ長さで置き換えるので、行番号はずれない
    let fenced = crate::shortcode::fence_highlight(text);
    let text: &str = &fenced;
    let mut out = Vec::new();
    let mut in_fence = false;
    // 冒頭のメタ情報 (front matter) の中の `# コメント` は見出しではない
    let skip = front_matter_lines(text);
    for (line, raw) in text.lines().enumerate().skip(skip) {
        let s = raw.trim_start();
        if s.starts_with("```") || s.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let level = s.bytes().take_while(|b| *b == b'#').count();
        if level == 0 || level > 6 {
            continue;
        }
        let rest = &s[level..];
        if !rest.starts_with(' ') && !rest.starts_with('\t') {
            continue;
        }
        let title = rest.trim().trim_end_matches('#').trim();
        out.push(OutlineItem {
            level,
            text: title.to_string(),
            line,
        });
    }
    out
}

/// 冒頭のメタ情報 (`---` で囲んだ YAML、`+++` で囲んだ TOML) の行数。無ければ 0
fn front_matter_lines(text: &str) -> usize {
    let mut lines = text.lines();
    let closes: &[&str] = match lines.next().map(str::trim_end) {
        Some("---") => &["---", "..."],
        Some("+++") => &["+++"],
        _ => return 0,
    };
    lines
        .position(|line| closes.contains(&line.trim_end()))
        .map_or(0, |i| i + 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_numbers_are_counted_incrementally() {
        let text = "a\nb\r\nc\n\nd";
        let mut lines = Lines::default();
        assert_eq!(lines.line_of(text, 0), 0);
        assert_eq!(lines.line_of(text, 2), 1);
        // 同じ位置をもう一度聞いても変わらない
        assert_eq!(lines.line_of(text, 2), 1);
        assert_eq!(lines.line_of(text, 5), 2);
        assert_eq!(lines.line_of(text, 8), 4);
        // 文書の外は末尾として数える
        assert_eq!(lines.line_of(text, 999), 4);
        // 前へ戻っても正しい
        assert_eq!(lines.line_of(text, 3), 1);
    }

    #[test]
    fn typst_headings_inside_blocks_are_found() {
        // 見出しは内容ブロックの中にも書ける。`=` のある節だけをたどっても見つかる
        let src = "text a = b\n#block[\n= Inner\n]\n#let x = 1\n= Last\n";
        let items = typst_outline(src);
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].line, items[0].text.as_str()), (2, "Inner"));
        assert_eq!((items[1].line, items[1].text.as_str()), (5, "Last"));
    }

    #[test]
    fn typst_headings_with_levels_and_lines() {
        let src = "#set page(width: 10cm)\n= Title\ntext\n== Sub *bold*\n\n=== Deep\n";
        let items = typst_outline(src);
        assert_eq!(items.len(), 3);
        assert_eq!(
            (items[0].level, items[0].line, items[0].text.as_str()),
            (1, 1, "Title")
        );
        assert_eq!((items[1].level, items[1].line), (2, 3));
        assert_eq!(items[1].text, "Sub *bold*");
        assert_eq!(
            (items[2].level, items[2].line, items[2].text.as_str()),
            (3, 5, "Deep")
        );
    }

    #[test]
    fn markdown_headings_skip_front_matter() {
        // 冒頭のメタ情報の中の `# コメント` は見出しにしない。行番号はずれない
        let src = "---\ntitle: x\n# comment\n---\n\n# A\n";
        let items = markdown_outline(src);
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].line, items[0].text.as_str()), (5, "A"));
        let src = "+++\n# comment\n+++\n# B\n";
        let items = markdown_outline(src);
        assert_eq!(items.len(), 1);
        assert_eq!((items[0].line, items[0].text.as_str()), (3, "B"));
        // 閉じていなければメタ情報ではない (横線と見出し)
        let src = "---\n# C\n";
        assert_eq!(markdown_outline(src).len(), 1);
    }

    #[test]
    fn markdown_headings_skip_fences_and_tags() {
        let src = "# A\n```\n# not heading\n```\n#notag\n## B ##\n";
        let items = markdown_outline(src);
        assert_eq!(items.len(), 2);
        assert_eq!(
            (items[0].level, items[0].line, items[0].text.as_str()),
            (1, 0, "A")
        );
        assert_eq!(
            (items[1].level, items[1].line, items[1].text.as_str()),
            (2, 5, "B")
        );
    }

    #[test]
    fn markdown_headings_skip_hugo_highlight_shortcodes() {
        let src = "# A\n{{< highlight bash>}}\n# comment\n$ ls\n{{< / highlight >}}\n## B\n";
        let items = markdown_outline(src);
        assert_eq!(items.len(), 2);
        assert_eq!((items[0].line, items[0].text.as_str()), (0, "A"));
        assert_eq!((items[1].line, items[1].text.as_str()), (5, "B"));
        // 閉じていない開きの後ろは、ふつうの Markdown として読む
        let src = "{{< highlight bash >}}\n# C\n";
        assert_eq!(markdown_outline(src).len(), 1);
    }

    #[test]
    fn tree_labels_draw_branches() {
        let item = |level: usize, text: &str| OutlineItem {
            level,
            text: text.into(),
            line: 0,
        };
        let items = [
            item(1, "A"),
            item(2, "B"),
            item(3, "C"),
            item(3, "D"),
            item(2, "E"),
            // 段が飛んでも 1 段深いだけ
            item(4, "F"),
            item(1, "G"),
            item(2, "H"),
        ];
        assert_eq!(
            labels(&items, true),
            [
                "A",
                "├ B",
                "│ ├ C",
                "│ └ D",
                "└ E",
                "\u{3000} └ F",
                "G",
                "└ H",
            ]
        );
        // 字下げの表示は今までどおり
        assert_eq!(labels(&items, false)[2], "        C");
        // 最上位より深い見出しから始まっても崩れない
        let items = [item(2, "X"), item(3, "Y"), item(2, "Z")];
        assert_eq!(labels(&items, true), ["X", "└ Y", "Z"]);
    }

    #[test]
    fn list_patches_keep_the_unchanged_headings() {
        let item = |level: usize, text: &str, _line: usize| {
            OutlineItem {
                level,
                text: text.into(),
                line: 0,
            }
            .label()
        };
        let old = [item(1, "A", 0), item(2, "B", 3), item(1, "C", 9)];
        // 行がずれただけ: 何も書き換えない
        let moved = [item(1, "A", 0), item(2, "B", 4), item(1, "C", 10)];
        let p = patch(&old, &moved).unwrap();
        assert_eq!((p.old_len, p.new_len), (0, 0));
        // 1 つ書き換え
        let renamed = [item(1, "A", 0), item(2, "Bx", 3), item(1, "C", 9)];
        assert_eq!(
            patch(&old, &renamed),
            Some(Patch {
                start: 1,
                old_len: 1,
                new_len: 1
            })
        );
        // 1 つ足す・1 つ消す
        let added = [
            item(1, "A", 0),
            item(2, "B", 3),
            item(2, "N", 5),
            item(1, "C", 9),
        ];
        assert_eq!(
            patch(&old, &added),
            Some(Patch {
                start: 2,
                old_len: 0,
                new_len: 1
            })
        );
        assert_eq!(
            patch(&added, &old),
            Some(Patch {
                start: 2,
                old_len: 1,
                new_len: 0
            })
        );
        // 同じ見出しが並んでいても、前後から数えた数が重ならない
        let twice = [item(1, "A", 0), item(1, "A", 1)];
        let once = [item(1, "A", 0)];
        let p = patch(&twice, &once).unwrap();
        assert_eq!((p.start, p.old_len, p.new_len), (1, 1, 0));
        // 多すぎるときは入れ直す
        let many: Vec<String> = (0..200).map(|i| item(1, &i.to_string(), i)).collect();
        assert_eq!(patch(&old, &many), None);
        assert!(patch(&[], &old).is_some());
    }

    #[test]
    fn label_indents_by_level() {
        let item = OutlineItem {
            level: 3,
            text: "x".into(),
            line: 0,
        };
        assert_eq!(item.label(), "        x");
    }
}
