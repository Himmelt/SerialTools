//! 日志行缓冲：按 id 覆盖续写行、按上限丢弃最早的行。
//!
//! 与渲染完全解耦（不依赖 GPUI），便于单测覆盖三种关键语义：
//!
//! 1. **续写行按 id 覆盖**：core 在「两条断帧规则都关闭」时会把同一帧的后续字节
//!    按**同一个 `id` 重新发出整行**（见 `core::lines::RxPipeline::feed`）。
//!    这里必须覆盖而不是追加，否则日志里会出现重复行。
//! 2. **行数上限**：超过 `Settings::log_max_lines` 丢弃最早的行；`0` 表示不限制。
//! 3. **被丢弃的续写行不再复活**：目标行已经被截断时，续写行直接丢弃，
//!    否则会在缓冲里凭空多出一行。
//!
//! 行 id 由 core 的全局自增计数器产生，缓冲内的 id 单调不减，
//! 因此「覆盖」可以用二分查找定位，无需为每行维护 id → 下标映射。

use std::collections::VecDeque;

use serialtools_core::types::LogLine;

/// 一次批量写入的结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppendOutcome {
    /// 新追加的行数
    pub appended: usize,
    /// 按同一 id 覆盖掉的续写行数
    pub overwritten: usize,
    /// 目标行已被截断 / 乱序，因而丢弃的续写行数
    pub stale: usize,
    /// 因超出上限被丢弃的最早行数
    pub evicted: usize,
    /// 内容被覆盖的行下标：续写行可能改变命中状态或折行高度，面板要按这些下标重判
    pub changed: Vec<u32>,
}

/// 日志行环形缓冲。
#[derive(Debug)]
pub struct LogBuffer {
    lines: VecDeque<LogLine>,
    max_lines: usize,
    /// 累计被丢弃的行数（诊断用）
    evicted_total: u64,
}

impl LogBuffer {
    /// `max_lines` 为 0 时表示不限制行数。
    pub fn new(max_lines: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            max_lines,
            evicted_total: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// 按下标取行（虚拟列表按可见区间取用，不克隆整段）。
    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn get(&self, ix: usize) -> Option<&LogLine> {
        self.lines.get(ix)
    }

    #[cfg(test)]
    pub fn evicted_total(&self) -> u64 {
        self.evicted_total
    }

    /// 清空全部行。
    pub fn clear(&mut self) {
        self.lines.clear();
    }

    /// 改上限；返回本次因为新上限而丢弃的行数。
    pub fn set_max_lines(&mut self, max_lines: usize) -> usize {
        self.max_lines = max_lines;
        self.evict_to_limit()
    }

    /// 批量写入一行序列，并按上限裁剪。
    pub fn extend<I>(&mut self, batch: I) -> AppendOutcome
    where
        I: IntoIterator<Item = LogLine>,
    {
        let mut out = AppendOutcome::default();
        for line in batch {
            match self.insert(line) {
                (Insert::Appended, _) => out.appended += 1,
                (Insert::Overwritten, Some(ix)) => {
                    out.overwritten += 1;
                    out.changed.push(ix as u32);
                }
                (Insert::Overwritten, None) => out.overwritten += 1,
                (Insert::Stale, _) => out.stale += 1,
            }
        }
        out.evicted = self.evict_to_limit();
        out
    }

    /// 写入单行；覆盖时返回被覆盖的行下标。
    fn insert(&mut self, line: LogLine) -> (Insert, Option<usize>) {
        match self.lines.back() {
            None => {
                self.lines.push_back(line);
                (Insert::Appended, None)
            }
            Some(last) if line.id > last.id => {
                self.lines.push_back(line);
                (Insert::Appended, None)
            }
            Some(last) if line.id == last.id => {
                // 最常见的情形：无断帧规则时，每批数据都续写最后一行
                let ix = self.lines.len() - 1;
                if let Some(slot) = self.lines.back_mut() {
                    *slot = line;
                }
                (Insert::Overwritten, Some(ix))
            }
            Some(_) => match self.lines.binary_search_by_key(&line.id, |l| l.id) {
                Ok(ix) => {
                    self.lines[ix] = line;
                    (Insert::Overwritten, Some(ix))
                }
                // id 落在缓冲之外（目标行已被截断）或缓冲乱序：丢弃，避免重复行
                Err(_) => (Insert::Stale, None),
            },
        }
    }

    /// 丢弃最早的行直到不超过上限，返回丢弃的行数。
    fn evict_to_limit(&mut self) -> usize {
        if self.max_lines == 0 {
            return 0;
        }
        let over = self.lines.len().saturating_sub(self.max_lines);
        for _ in 0..over {
            self.lines.pop_front();
        }
        self.evicted_total += over as u64;
        over
    }
}

enum Insert {
    Appended,
    Overwritten,
    Stale,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u64, text: &str) -> LogLine {
        LogLine {
            id,
            dir: serialtools_core::types::LineDir::Rx,
            ts: id,
            text: text.to_string(),
            hex_text: String::new(),
            eol: None,
        }
    }

    #[test]
    fn appends_new_lines_in_order() {
        let mut b = LogBuffer::new(100);
        let out = b.extend(vec![line(1, "a"), line(2, "b")]);
        assert_eq!(out.appended, 2);
        assert_eq!(b.len(), 2);
        assert_eq!(b.get(0).unwrap().text, "a");
        assert_eq!(b.get(1).unwrap().text, "b");
    }

    #[test]
    fn continuation_line_overwrites_same_id() {
        let mut b = LogBuffer::new(100);
        b.extend(vec![line(7, "AB")]);
        // core 按同一 id 重新发出整行
        let out = b.extend(vec![line(7, "ABCD")]);
        assert_eq!(out.appended, 0);
        assert_eq!(out.overwritten, 1);
        assert_eq!(b.len(), 1);
        assert_eq!(b.get(0).unwrap().text, "ABCD");
    }

    #[test]
    fn continuation_of_an_earlier_line_overwrites_in_place() {
        let mut b = LogBuffer::new(100);
        b.extend(vec![line(1, "a"), line(2, "b"), line(3, "c")]);
        let out = b.extend(vec![line(2, "B!")]);
        assert_eq!(out.overwritten, 1);
        assert_eq!(b.len(), 3);
        assert_eq!(b.get(1).unwrap().text, "B!");
    }

    #[test]
    fn evicts_oldest_beyond_limit() {
        let mut b = LogBuffer::new(3);
        let out = b.extend(vec![line(1, "a"), line(2, "b"), line(3, "c"), line(4, "d")]);
        assert_eq!(out.evicted, 1);
        assert_eq!(b.len(), 3);
        assert_eq!(b.get(0).unwrap().id, 2);
        assert_eq!(b.evicted_total(), 1);
    }

    #[test]
    fn replayed_rx_after_local_line_can_continue_with_new_id() {
        let mut b = LogBuffer::new(100);
        b.extend(vec![line(10, "old rx"), line(20, "tx while paused")]);
        let resumed = b.extend(vec![line(30, "new rx suffix")]);
        assert_eq!(resumed.appended, 1);
        assert_eq!(resumed.stale, 0);

        let continued = b.extend(vec![line(30, "new rx suffix!")]);
        assert_eq!(continued.overwritten, 1);
        assert_eq!(continued.stale, 0);
        assert_eq!(b.len(), 3);
        assert_eq!(b.get(2).unwrap().text, "new rx suffix!");
    }

    #[test]
    fn continuation_of_an_evicted_line_is_dropped() {
        let mut b = LogBuffer::new(2);
        b.extend(vec![line(1, "a"), line(2, "b"), line(3, "c")]);
        // id=1 已被截断，续写它不能凭空多出一行
        let out = b.extend(vec![line(1, "a-extended")]);
        assert_eq!(out.stale, 1);
        assert_eq!(out.appended, 0);
        assert_eq!(b.len(), 2);
        assert_eq!(b.get(0).unwrap().id, 2);
    }

    #[test]
    fn zero_limit_means_unlimited() {
        let mut b = LogBuffer::new(0);
        let out = b.extend((1..=1000).map(|i| line(i, "x")));
        assert_eq!(out.evicted, 0);
        assert_eq!(b.len(), 1000);
    }

    #[test]
    fn lowering_the_limit_evicts_immediately() {
        let mut b = LogBuffer::new(100);
        b.extend((1..=10).map(|i| line(i, "x")));
        assert_eq!(b.set_max_lines(4), 6);
        assert_eq!(b.len(), 4);
        assert_eq!(b.get(0).unwrap().id, 7);
    }

    #[test]
    fn clear_drops_everything() {
        let mut b = LogBuffer::new(100);
        b.extend(vec![line(1, "a")]);
        b.clear();
        assert!(b.is_empty());
        assert!(b.get(0).is_none());
    }

    #[test]
    fn overwrite_reports_changed_indices() {
        let mut b = LogBuffer::new(100);
        b.extend(vec![line(1, "a"), line(2, "b")]);

        // 续写最后一行：下标是末尾
        let out = b.extend(vec![line(2, "B!")]);
        assert_eq!(out.changed, vec![1]);

        // 续写更早的行：二分定位到的下标
        let out = b.extend(vec![line(1, "A!")]);
        assert_eq!(out.changed, vec![0]);
        assert_eq!(b.get(0).unwrap().text, "A!");
    }
}
