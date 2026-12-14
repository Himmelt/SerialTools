//! 日志选区的坐标模型（终端式）。
//!
//! 选区的两个端点都存在**缓冲坐标**上：`(行号, 行内字节列)`。
//! 屏幕坐标只用来做命中测试，不存进选区——这样滚动、头部裁剪、切换会话
//! 都不会让选区失效，也就不会出现"拖到边缘选区整段消失"的问题。
//!
//! 与列表版的行渲染保持一致：列号指的是**该行正文的显示文本**（含结尾符标签），
//! 时间戳与方向标签不属于选区。

use std::ops::Range;

/// 缓冲里的一个位置：第 `row` 行的第 `col` 个字节。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

impl Pos {
    pub fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

/// 一个选区：锚点（按下处）与焦点（当前拖动处）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogSelection {
    anchor: Pos,
    focus: Pos,
}

impl LogSelection {
    /// 从锚点开始（此时焦点与锚点重合，还选不到任何东西）。
    pub fn collapsed(at: Pos) -> Self {
        Self {
            anchor: at,
            focus: at,
        }
    }

    /// 直接指定两端点（跨行选区只在测试里直接构造，界面侧一律从按下处开始拖）。
    #[cfg(test)]
    pub fn with(anchor: Pos, focus: Pos) -> Self {
        Self { anchor, focus }
    }

    #[cfg(test)]
    pub fn anchor(&self) -> Pos {
        self.anchor
    }

    pub fn focus(&self) -> Pos {
        self.focus
    }

    /// 拖动中更新焦点。
    pub fn set_focus(&mut self, focus: Pos) {
        self.focus = focus;
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.focus
    }

    /// 归一化后的区间：起点在前、终点在后（向上拖选也一样）。
    pub fn ordered(&self) -> (Pos, Pos) {
        if self.anchor <= self.focus {
            (self.anchor, self.focus)
        } else {
            (self.focus, self.anchor)
        }
    }

    /// 第 `row` 行被选中的字节区间；`None` 表示这一行没有任何选中部分。
    ///
    /// `line_len` 是该行显示文本的字节长度，用来把越界的列夹回行内
    /// （拖动过程中行内容可能变长/变短）。
    pub fn range_in_row(&self, row: usize, line_len: usize) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if row < start.row || row > end.row {
            return None;
        }
        let lo = if row == start.row {
            start.col.min(line_len)
        } else {
            0
        };
        let hi = if row == end.row {
            end.col.min(line_len)
        } else {
            line_len
        };
        (lo < hi).then_some(lo..hi)
    }

    /// 按行拼出复制文本（行间用 `\n`，首尾行按列截断）。
    ///
    /// 列号来自命中测试，可能落在多字节字符中间，这里统一向**前**吸附到
    /// 字符边界，避免切片 panic。
    pub fn copy_text<F>(&self, mut text_of: F) -> String
    where
        F: FnMut(usize) -> Option<String>,
    {
        let (start, end) = self.ordered();
        let mut out = String::new();
        for row in start.row..=end.row {
            let Some(text) = text_of(row) else {
                continue;
            };
            let len = text.len();
            let lo = if row == start.row {
                floor_boundary(&text, start.col.min(len))
            } else {
                0
            };
            let hi = if row == end.row {
                floor_boundary(&text, end.col.min(len))
            } else {
                len
            };
            if lo >= hi {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&text[lo..hi]);
        }
        out
    }

    /// 缓冲头部丢弃 `n` 行后修正选区；返回选区是否仍然有效。
    ///
    /// 整个选区都在被裁掉的头部时返回 `false`，调用方应丢弃选区。
    pub fn on_evict(&mut self, n: usize) -> bool {
        if n == 0 {
            return !self.is_empty();
        }
        if self.anchor.row < n && self.focus.row < n {
            return false;
        }
        self.anchor.row = self.anchor.row.saturating_sub(n);
        self.focus.row = self.focus.row.saturating_sub(n);
        true
    }
}

/// 把字节下标向前吸附到字符边界。
fn floor_boundary(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

#[cfg(test)]
mod tests {
    use super::{LogSelection, Pos};

    /// 三行文本，用来验证跨行复制。
    fn lines(row: usize) -> Option<String> {
        ["alpha", "bravo", "charlie"]
            .get(row)
            .map(|text| text.to_string())
    }

    #[test]
    fn copy_takes_partial_first_and_last_rows() {
        let selection = LogSelection::with(Pos::new(0, 2), Pos::new(2, 3));
        assert_eq!(selection.copy_text(lines), "pha\nbravo\ncha");
    }

    #[test]
    fn reversed_drag_copies_in_document_order() {
        // 从右下往左上拖：锚点在后、焦点在前
        let selection = LogSelection::with(Pos::new(2, 3), Pos::new(0, 2));
        assert_eq!(selection.copy_text(lines), "pha\nbravo\ncha");
        assert_eq!(selection.ordered(), (Pos::new(0, 2), Pos::new(2, 3)));
    }

    #[test]
    fn range_in_row_covers_first_middle_last_rows() {
        let selection = LogSelection::with(Pos::new(0, 2), Pos::new(2, 3));
        assert_eq!(selection.range_in_row(0, 5), Some(2..5));
        assert_eq!(selection.range_in_row(1, 5), Some(0..5));
        assert_eq!(selection.range_in_row(2, 7), Some(0..3));
        assert_eq!(selection.range_in_row(3, 5), None);
    }

    #[test]
    fn single_row_selection_is_bounded_by_columns() {
        let selection = LogSelection::with(Pos::new(1, 1), Pos::new(1, 4));
        assert_eq!(selection.range_in_row(1, 5), Some(1..4));
        assert_eq!(selection.range_in_row(0, 5), None);
        assert_eq!(selection.copy_text(lines), "rav");
    }

    #[test]
    fn evict_shifts_rows_and_reports_loss() {
        let mut selection = LogSelection::with(Pos::new(2, 1), Pos::new(4, 1));
        assert!(selection.on_evict(2));
        assert_eq!(selection.anchor(), Pos::new(0, 1));
        assert_eq!(selection.focus(), Pos::new(2, 1));

        // 整段都在被裁掉的头部 → 选区作废
        let mut selection = LogSelection::with(Pos::new(0, 0), Pos::new(1, 3));
        assert!(!selection.on_evict(5));
    }

    #[test]
    fn column_beyond_line_end_clamps_instead_of_panicking() {
        let selection = LogSelection::with(Pos::new(0, 1), Pos::new(0, 99));
        assert_eq!(selection.copy_text(lines), "lpha");
    }

    #[test]
    fn multibyte_columns_snap_to_char_boundary() {
        // "中文abc"：中文各占 3 字节。列号 2 落在「中」中间 → 向前吸附到 0；
        // 列号 7 落在 'b' 前，属于字符边界，保留。
        let text = "中文abc";
        let selection = LogSelection::with(Pos::new(0, 2), Pos::new(0, 7));
        let copied = selection.copy_text(|_| Some(text.to_string()));
        assert_eq!(copied, "中文a");
    }

    #[test]
    fn empty_selection_copies_nothing() {
        let selection = LogSelection::collapsed(Pos::new(1, 2));
        assert!(selection.is_empty());
        assert_eq!(selection.copy_text(lines), "");
    }
}
