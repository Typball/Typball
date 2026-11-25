//! Typst の色分け (変更された所だけ解析して付け直す)
//!
//! Typst は `typst-syntax` で構文木を作り、葉ごとに [`highlight`] のタグを Scintilla のスタイル番号に
//! 割り当てる。文書が大きいと、変更のたびに全文を解析して構文木を全部たどるのは重い (2 MB で 1 文字
//! 170 ms)。ここでは前回の構文木を持っておき、変わった所だけを解析し直して
//! ([`Source::edit`] の差分解析)、解析し直された範囲の葉だけにスタイルを付け直す。
//!
//! # エディタのスタイルとの合わせ方
//!
//! Scintilla は文字ごとにスタイルを 1 バイト持ち、文字の挿入・削除に合わせてずらす (挿入された文字は
//! スタイル 0)。同じものを手元にも持っておき ([`TypstStyler::styles`])、手元で付け直した範囲だけを
//! エディタに送る。
//!
//! 手元の控えは「前の全文と今の全文の、共通の先頭・末尾を除いた部分が置き換わった」とみなしてずらすが、
//! 実際に挿入・削除された位置はそれより前のことがある (`aaa` に `a` を 1 つ足したとき、どこに足したかは
//! 全文からは分からない)。そのずれうる範囲 (同じ並びが続いている所) もエディタに送り直す。
//! 1 回の挿入・削除ではない変化 (読み込み、まとめての置換など) は、全体を送り直す。

use std::ops::Range;

use typst_syntax::{highlight, LinkedNode, Source, SyntaxNode, Tag};
use wxdragon::prelude::*;

use crate::scintilla;

/// 解析し直された範囲の外で、スタイルを付け直す字句の数 (前後それぞれ)。字句の色は隣の字句で決まることが
/// ある (`#f` の後ろに `(` が来ると関数の色になる、など)。`highlight` が見るのは 2 つ先までなので、
/// 余裕を持って 3 つ
const NEIGHBOURS: usize = 3;

/// typst-syntax の Tag → Scintilla のスタイル番号 (0 は既定スタイル、1.. が各タグ)。[`crate::editor`] と同じ
fn style_of(tag: Tag) -> u8 {
    tag as u8 + 1
}

/// Typst の文書 1 つぶんの、構文木とスタイルの控え
pub struct TypstStyler {
    source: Source,
    /// エディタに付けてあるスタイル (全文の 1 バイトごとに 1 つ)
    styles: Vec<u8>,
}

impl TypstStyler {
    /// 全文を解析して、エディタの全文にスタイルを付ける
    pub fn new(stc: &StyledTextCtrl, text: &str) -> Self {
        let source = Source::detached(text);
        let styles = full_styles(source.root(), text.len());
        push(stc, &styles, 0..styles.len());
        Self { source, styles }
    }

    /// エディタの全文が `text` に変わった: 変わった所を解析し直して、スタイルを付け直す。
    /// `single` は、前回からの変化が 1 回の挿入か 1 回の削除だけのとき true (それ以外は全体を送り直す)
    pub fn update(&mut self, stc: &StyledTextCtrl, text: &str, single: bool) {
        let changed = apply_edit(&mut self.source, &mut self.styles, text);
        let all = 0..self.styles.len();
        match changed {
            Some(range) if single => push(stc, &self.styles, range),
            // 何度も挿入・削除された後は、エディタのスタイルがどこで 0 に戻っているか分からない
            _ if !single => push(stc, &self.styles, all),
            _ => push(stc, &self.styles, 0..0),
        }
    }

    /// 全文を解析し直して、差分の解析で付けたスタイルと違う所があれば付け直す。
    ///
    /// typst-syntax の差分解析は、書きかけで文法の崩れた文書では、全文を解析したときと違う構文木を
    /// 返すことがある (乱数のテストで 5000 回の編集に 1 回ほど)。入力が止まったときにここで合わせ直す
    pub fn resync(&mut self, stc: &StyledTextCtrl, text: &str) {
        let source = Source::detached(text);
        let styles = full_styles(source.root(), text.len());
        self.source = source;
        if styles == self.styles {
            return;
        }
        // 違う所を含む範囲だけ送る
        let first = std::iter::zip(&styles, &self.styles)
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        let last = std::iter::zip(styles.iter().rev(), self.styles.iter().rev())
            .position(|(a, b)| a != b)
            .map_or(styles.len(), |n| styles.len() - n);
        self.styles = styles;
        push(stc, &self.styles, first..last.max(first));
    }

    /// 今の全文の構文木
    pub fn root(&self) -> &SyntaxNode {
        self.source.root()
    }
}

/// 手元のスタイルの `range` をエディタに送る。送った後、「文書の終わりまでスタイルを付けてある」ことに
/// しておく (文字を挿入すると Scintilla はそこから先を「まだ」とみなし、描くたびにスタイルを求めてくる)
fn push(stc: &StyledTextCtrl, styles: &[u8], range: Range<usize>) {
    const SCI_SETSTYLINGEX: i32 = 2073;
    let range = range.start.min(styles.len())..range.end.min(styles.len());
    if !range.is_empty() {
        stc.start_styling(scintilla::pos(range.start));
        scintilla::send(
            stc,
            SCI_SETSTYLINGEX,
            range.len(),
            styles[range].as_ptr() as isize,
        );
    }
    stc.start_styling(scintilla::pos(styles.len()));
}

/// `source` と `styles` (どちらも前の全文のもの) を、今の全文 `new` のものにする。
/// 戻り値は、エディタに送り直すスタイルの範囲 (前回からの変化が 1 回の挿入か削除だったとして)。
/// 全文が変わっていなければ None
fn apply_edit(source: &mut Source, styles: &mut Vec<u8>, new: &str) -> Option<Range<usize>> {
    let (prefix, suffix) = source.lines().replacement_range(new)?;
    let old = source.text();
    let replace = prefix..old.len() - suffix;
    let with = &new[prefix..new.len() - suffix];

    // エディタのスタイルが手元の控えとずれうる範囲 (今の全文での位置)。実際に挿入・削除された位置は
    // `prefix` より前かもしれない: その場合、そこから `prefix` までは挿入・削除した長さの周期で同じ並びが続く
    let window = if replace.is_empty() {
        let (bytes, len) = (new.as_bytes(), with.len());
        let mut start = prefix;
        while start > 0 && bytes[start - 1] == bytes[start - 1 + len] {
            start -= 1;
        }
        start..prefix + len
    } else if with.is_empty() {
        let (bytes, len) = (old.as_bytes(), replace.len());
        let mut start = prefix;
        while start > 0 && bytes[start - 1] == bytes[start - 1 + len] {
            start -= 1;
        }
        start..prefix
    } else {
        // 1 回の挿入・削除ではない (置き換え)。全体を送り直す
        0..new.len()
    };

    let reparsed = source.edit(replace.clone(), with);
    styles.splice(replace, std::iter::repeat_n(0, with.len()));
    debug_assert_eq!(styles.len(), new.len());
    let styled = restyle_range(source.root(), styles, reparsed);
    Some(window.start.min(styled.start)..window.end.max(styled.end))
}

/// 構文木から全文のスタイルを作る
fn full_styles(root: &SyntaxNode, len: usize) -> Vec<u8> {
    let mut styles = vec![0; len];
    restyle_range(root, &mut styles, 0..len);
    styles
}

/// `range` にかかる葉と、その前後の字句 ([`NEIGHBOURS`]) のスタイルを `styles` に書く。
/// 戻り値は書いた範囲
fn restyle_range(root: &SyntaxNode, styles: &mut [u8], range: Range<usize>) -> Range<usize> {
    // 空の範囲 (文字を消しただけ) でも、その位置の葉は見る
    let range = range.start.saturating_sub(1)..(range.end + 1).min(styles.len());
    let mut walk = Walk {
        styles,
        range: range.clone(),
        written: range.start..range.start,
        first: None,
        last: None,
    };
    walk.fill(&LinkedNode::new(root), 0);
    let (first, last) = (walk.first.take(), walk.last.take());
    let mut leaf = first;
    for _ in 0..NEIGHBOURS {
        leaf = leaf.and_then(|l| l.prev_leaf());
        let Some(l) = &leaf else { break };
        walk.write(l, own_style(l));
    }
    let mut leaf = last;
    for _ in 0..NEIGHBOURS {
        leaf = leaf.and_then(|l| l.next_leaf());
        let Some(l) = &leaf else { break };
        walk.write(l, own_style(l));
    }
    walk.written
}

/// 葉のスタイル: 自分か、いちばん近い祖先のタグ (タグの付いた節の中の葉は、その色になる)
fn own_style(leaf: &LinkedNode) -> u8 {
    let mut node = Some(leaf);
    while let Some(n) = node {
        if let Some(tag) = highlight(n) {
            return style_of(tag);
        }
        node = n.parent();
    }
    0
}

struct Walk<'a, 's> {
    styles: &'s mut [u8],
    /// この範囲にかかる葉だけを見る
    range: Range<usize>,
    /// スタイルを書いた範囲
    written: Range<usize>,
    /// 範囲にかかった最初と最後の葉
    first: Option<LinkedNode<'a>>,
    last: Option<LinkedNode<'a>>,
}

impl<'a> Walk<'a, '_> {
    /// `node` の下の、範囲にかかる葉にスタイルを書く。`inherited` は祖先のタグのスタイル
    fn fill(&mut self, node: &LinkedNode<'a>, inherited: u8) {
        let style = highlight(node).map(style_of).unwrap_or(inherited);
        let mut children = node.children().peekable();
        if children.peek().is_none() {
            self.write(node, style);
            if node.len() > 0 {
                if self.first.is_none() {
                    self.first = Some(node.clone());
                }
                self.last = Some(node.clone());
            }
            return;
        }
        for child in children {
            let start = child.offset();
            if start >= self.range.end {
                break;
            }
            if start + child.len() > self.range.start {
                self.fill(&child, style);
            }
        }
    }

    fn write(&mut self, leaf: &LinkedNode, style: u8) {
        let start = leaf.offset().min(self.styles.len());
        let end = (leaf.offset() + leaf.len()).min(self.styles.len());
        if start >= end {
            return;
        }
        self.styles[start..end].fill(style);
        if self.written.is_empty() {
            self.written = start..end;
        } else {
            self.written = self.written.start.min(start)..self.written.end.max(end);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 前の全文の `at` から `remove` バイトを消して `insert` を入れる (どちらか片方だけ)。
    /// 手元の控えも、エディタ側 (実際の位置でずらしたスタイルに、送り直す範囲を上書きしたもの) も、
    /// 構文木の全部の葉から作ったスタイルと同じになること。
    ///
    /// 戻り値は、差分解析の構文木が全文を解析し直したものと同じ色分けになったか。typst-syntax の
    /// 差分解析は、書きかけで文法の崩れた文書では全文の解析と違う木を返すことがある
    /// ([`TypstStyler::resync`] で合わせ直す)
    fn check(
        source: &mut Source,
        styles: &mut Vec<u8>,
        at: usize,
        remove: usize,
        insert: &str,
    ) -> bool {
        assert!(remove == 0 || insert.is_empty());
        let old = source.text().to_string();
        let mut new = old.clone();
        new.replace_range(at..at + remove, insert);
        // エディタ側: 実際に挿入・削除した位置でずれる
        let mut editor = styles.clone();
        editor.splice(at..at + remove, std::iter::repeat_n(0, insert.len()));

        let pushed = apply_edit(source, styles, &new);
        assert_eq!(source.text(), new);
        let tree = full_styles(source.root(), new.len());
        assert_eq!(
            *styles, tree,
            "styles differ after editing {old:?} at {at} (-{remove} +{insert:?})"
        );
        if let Some(range) = pushed {
            editor[range.clone()].copy_from_slice(&styles[range]);
        }
        assert_eq!(
            editor, tree,
            "editor styles differ after editing {old:?} at {at} (-{remove} +{insert:?})"
        );
        tree == full_styles(&typst_syntax::parse(&new), new.len())
    }

    fn start(text: &str) -> (Source, Vec<u8>) {
        let source = Source::detached(text);
        let styles = full_styles(source.root(), text.len());
        (source, styles)
    }

    #[test]
    fn full_styles_follow_the_tags() {
        let text = "= Title\n#let x = 1 // c\n";
        let styles = full_styles(&typst_syntax::parse(text), text.len());
        assert_eq!(styles.len(), text.len());
        assert_eq!(styles[0], style_of(Tag::Heading));
        assert_eq!(styles[text.find("let").unwrap()], style_of(Tag::Keyword));
        assert_eq!(styles[text.find("1 //").unwrap()], style_of(Tag::Number));
        assert_eq!(styles[text.find("//").unwrap()], style_of(Tag::Comment));
    }

    #[test]
    fn a_neighbour_changes_colour_with_the_edit() {
        // `#f` は補間の色、`(` が付くと関数の色
        let (mut source, mut styles) = start("text #f more\n");
        assert!(check(&mut source, &mut styles, 7, 0, "("));
        assert!(check(&mut source, &mut styles, 8, 0, ")"));
        assert!(check(&mut source, &mut styles, 7, 2, ""));
        // 見出しの印を消す・戻す
        let (mut source, mut styles) = start("= A\ntext *b* text\n");
        assert!(check(&mut source, &mut styles, 0, 1, ""));
        assert!(check(&mut source, &mut styles, 0, 0, "="));
        // コメントを開く・閉じる
        let (mut source, mut styles) = start("a *b* c\n#let x = 1\nd _e_ f\n");
        assert!(check(&mut source, &mut styles, 0, 0, "/*"));
        assert!(check(&mut source, &mut styles, 12, 0, "*/"));
        assert!(check(&mut source, &mut styles, 0, 2, ""));
    }

    #[test]
    fn an_edit_inside_repeated_text_is_found() {
        // 同じ並びの途中に足した・消したとき、全文からは位置が決まらない
        let (mut source, mut styles) = start("*a* *a* *a* *a*\n");
        assert!(check(&mut source, &mut styles, 0, 0, "*a* "));
        assert!(check(&mut source, &mut styles, 4, 4, ""));
        assert!(check(&mut source, &mut styles, 1, 0, "a"));
        assert!(check(&mut source, &mut styles, 0, 1, ""));
        let (mut source, mut styles) = start("= H\n= H\n= H\ntext\n");
        assert!(check(&mut source, &mut styles, 0, 0, "= H\n"));
        assert!(check(&mut source, &mut styles, 0, 4, ""));
        assert!(check(&mut source, &mut styles, 4, 0, "="));
    }

    /// 決まった並びの乱数 (テストを毎回同じにする)
    struct Rng(u64);

    impl Rng {
        fn next(&mut self, below: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % below.max(1) as u64) as usize
        }
    }

    const PIECES: &[&str] = &[
        "= 見出し\n",
        "== Sub *bold*\n",
        "本文です。plain text ",
        "*強調* ",
        "_emph_ ",
        "`raw` ",
        "```rust\nfn main() {}\n```\n",
        "$x^2 + y_1$ ",
        "#let x = 1\n",
        "#let f(a, b: 2) = a + b\n",
        "#f(1, b: 3)[body *b*] ",
        "#show heading: it => it.body\n",
        "#set text(size: 12pt, fill: red)\n",
        "#if x > 1 { \"yes\" } else [no] ",
        "#text.with(size: 1em)(\"s\") ",
        "- item\n",
        "+ numbered\n",
        "/ Term: description\n",
        "// line comment\n",
        "/* block */ ",
        "<label> ",
        "@ref ",
        "https://example.com ",
        "\\* escaped ",
        "#import \"a.typ\": b, c\n",
        "\n\n",
        "\"string\" ",
        "#(1, 2).at(0) ",
        "#x.y.z ",
        "[content] ",
        "{ let y = 2; y } ",
    ];

    const CHARS: &[&str] = &[
        "*", "_", "#", "$", "[", "]", "{", "}", "(", ")", "/", "\"", "=", "-", ":", "\n", " ", "a",
        "x", "あ", "`", "<", ">", "@", "\\", ",", ".", "+", "1", ";",
    ];

    #[test]
    fn random_edits_match_a_full_restyle() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut edits, mut diverged) = (0, 0);
        for round in 0..40 {
            let mut text = String::new();
            for _ in 0..rng.next(30) + 2 {
                text.push_str(PIECES[rng.next(PIECES.len())]);
            }
            let (mut source, mut styles) = start(&text);
            for _ in 0..120 {
                let text = source.text().to_string();
                let boundaries: Vec<usize> = (0..=text.len())
                    .filter(|i| text.is_char_boundary(*i))
                    .collect();
                let at = boundaries[rng.next(boundaries.len())];
                let same = match rng.next(10) {
                    0..=3 => {
                        let piece = CHARS[rng.next(CHARS.len())];
                        check(&mut source, &mut styles, at, 0, piece)
                    }
                    4..=5 => {
                        let piece = PIECES[rng.next(PIECES.len())];
                        check(&mut source, &mut styles, at, 0, piece)
                    }
                    6 => {
                        // すぐ後ろと同じ文字をもう 1 つ (位置が決まらない挿入)
                        let Some(c) = text[at..].chars().next() else {
                            continue;
                        };
                        check(&mut source, &mut styles, at, 0, c.encode_utf8(&mut [0; 4]))
                    }
                    _ => {
                        let later: Vec<usize> =
                            boundaries.iter().copied().filter(|b| *b > at).collect();
                        if later.is_empty() {
                            continue;
                        }
                        let end = later[rng.next(later.len().min(12))];
                        check(&mut source, &mut styles, at, end - at, "")
                    }
                };
                edits += 1;
                if !same {
                    // 差分解析が全文の解析とずれた: 合わせ直してから続ける
                    diverged += 1;
                    let text = source.text().to_string();
                    (source, styles) = start(&text);
                }
            }
            assert!(source.text().len() < 1_000_000, "round {round}");
        }
        eprintln!("{diverged} of {edits} edits diverged from a full parse");
        assert!(
            edits > 3000 && diverged * 20 < edits,
            "{diverged} of {edits}"
        );
    }
}
