//! 过滤后的行下标表：只包含命中搜索关键字的行，按缓冲下标升序。
//!
//! 纯数据结构，不依赖 GPUI，可直接单测。日志面板用它把「显示行号」映射到
//! 「缓冲行号」：虚拟列表按下标取行时多一跳 `get()`，但不必每帧重建过滤结果。
//!
//! 维护策略与 [`super::log_buffer::LogBuffer`] 的写入语义对齐：
//!
//! - **尾部追加**：只判定新行，命中就 `push`（最常见的路径，O(新增行数)）；
//! - **头部剔除**：缓冲裁剪后整体下标左移，可见表同步 `retain` + 平移；
//! - **行内覆盖**：续写行可能由「不命中」变成「命中」（或反之），二分定位后就地插入 / 移除；
//! - **重建**：查询、选项、HEX 开关变化时整表重算。
//!
//! `epoch` 记录**结构性变化**（重建、插入、移除），尾部追加与头部剔除不改变
//! 「第 i 个显示行对应哪一行」以外的顺序关系里的定位语义，但要由调用方用返回的
//! 剔除行数扣减尺寸表，所以这里不把剔除算作 epoch 变化。

/// 过滤后的显示行表。
#[derive(Debug, Default)]
pub struct FilterIndex {
    /// 命中的缓冲行下标，升序
    visible: Vec<u32>,
    /// 结构性变化计数
    epoch: u64,
}

impl FilterIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// 显示行数。
    pub fn len(&self) -> usize {
        self.visible.len()
    }

    /// 结构版本号：每次重建 / 插入 / 移除都自增。
    #[allow(dead_code)]
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// 显示行号 → 缓冲行号。
    pub fn get(&self, display_ix: usize) -> Option<usize> {
        self.visible.get(display_ix).map(|ix| *ix as usize)
    }

    /// 缓冲行号 → 显示行号。
    #[allow(dead_code)]
    pub fn position(&self, buffer_ix: usize) -> Option<usize> {
        self.visible.binary_search(&(buffer_ix as u32)).ok()
    }

    /// 整表重建。`hit(ix)` 判定缓冲第 `ix` 行是否命中。
    pub fn rebuild<F>(&mut self, total: usize, mut hit: F)
    where
        F: FnMut(usize) -> bool,
    {
        let mut visible = Vec::new();
        for ix in 0..total {
            if hit(ix) {
                visible.push(ix as u32);
            }
        }
        self.visible = visible;
        self.epoch += 1;
    }

    /// 清空（不改变 epoch 语义之外的行为：列表变空也算结构性变化）。
    pub fn clear(&mut self) {
        if !self.visible.is_empty() {
            self.visible.clear();
            self.epoch += 1;
        }
    }

    /// 缓冲头部被裁掉 `evicted` 行：同步剔除并平移，返回被剔除的显示行数。
    ///
    /// 不递增 `epoch`：调用方需要按返回值扣减尺寸表头部。
    pub fn on_evict(&mut self, evicted: usize) -> usize {
        if evicted == 0 {
            return 0;
        }
        let before = self.visible.len();
        let evicted = evicted as u32;
        self.visible.retain(|ix| *ix >= evicted);
        for ix in &mut self.visible {
            *ix -= evicted;
        }
        before - self.visible.len()
    }

    /// 尾部追加了缓冲行 `[start, total)`：只判定这一段。
    pub fn on_append<F>(&mut self, start: usize, total: usize, mut hit: F)
    where
        F: FnMut(usize) -> bool,
    {
        for ix in start..total {
            if hit(ix) {
                self.visible.push(ix as u32);
            }
        }
    }

    /// 缓冲第 `buffer_ix` 行的内容被覆盖后重新判定。
    ///
    /// 命中状态变了就插入 / 移除并递增 `epoch`；没变则什么也不做。
    pub fn update(&mut self, buffer_ix: usize, hit: bool) {
        let ix = buffer_ix as u32;
        match self.visible.binary_search(&ix) {
            Ok(pos) if !hit => {
                self.visible.remove(pos);
                self.epoch += 1;
            }
            Ok(_) => {}
            Err(pos) if hit => {
                self.visible.insert(pos, ix);
                self.epoch += 1;
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 用一组文本模拟缓冲，命中判定 = 是否包含 `key`。
    fn rebuild(index: &mut FilterIndex, lines: &[&str], key: &str) {
        index.rebuild(lines.len(), |ix| lines[ix].contains(key));
    }

    #[test]
    fn rebuild_keeps_only_matching_rows() {
        let lines = ["AT", "status", "AT+1"];
        let mut index = FilterIndex::new();
        rebuild(&mut index, &lines, "AT");
        assert_eq!(index.len(), 2);
        assert_eq!(index.get(0), Some(0));
        assert_eq!(index.get(1), Some(2));
        assert_eq!(index.position(2), Some(1));
        assert_eq!(index.position(1), None);
        assert_eq!(index.epoch(), 1);
    }

    #[test]
    fn on_append_only_judges_the_new_tail() {
        let mut index = FilterIndex::new();
        rebuild(&mut index, &["AT", "no"], "AT");
        let all = ["AT", "no", "AT!", "x"];
        index.on_append(2, 4, |ix| all[ix].contains("AT"));
        assert_eq!(index.len(), 2);
        assert_eq!(index.get(1), Some(2));
        // 尾部追加不算结构性变化
        assert_eq!(index.epoch(), 1);
    }

    #[test]
    fn on_evict_rebases_and_reports_removed_rows() {
        let lines = ["AT", "no", "AT!", "AT?"];
        let mut index = FilterIndex::new();
        rebuild(&mut index, &lines, "AT");
        assert_eq!(index.len(), 3);

        // 头部裁掉 2 行：命中行 0 被剔除，其余下标左移
        let removed = index.on_evict(2);
        assert_eq!(removed, 1);
        assert_eq!(index.len(), 2);
        assert_eq!(index.get(0), Some(0)); // 原第 2 行
        assert_eq!(index.get(1), Some(1)); // 原第 3 行
    }

    #[test]
    fn update_inserts_a_row_that_started_matching() {
        let lines = ["AT", "AT+1"];
        let mut index = FilterIndex::new();
        rebuild(&mut index, &lines[..1], "AT");
        let epoch = index.epoch();
        // 第 1 行被续写后开始命中
        index.update(1, true);
        assert_eq!(index.len(), 2);
        assert_eq!(index.get(1), Some(1));
        assert!(index.epoch() > epoch);
    }

    #[test]
    fn update_removes_a_row_that_stopped_matching() {
        let mut index = FilterIndex::new();
        rebuild(&mut index, &["AT", "AT+1"], "AT");
        let epoch = index.epoch();
        index.update(1, false);
        assert_eq!(index.len(), 1);
        assert_eq!(index.position(1), None);
        assert!(index.epoch() > epoch);
    }

    #[test]
    fn update_without_status_change_is_a_noop() {
        let mut index = FilterIndex::new();
        rebuild(&mut index, &["AT", "AT+1"], "AT");
        let epoch = index.epoch();
        index.update(1, true);
        index.update(0, true);
        assert_eq!(index.len(), 2);
        assert_eq!(index.epoch(), epoch);
    }

    #[test]
    fn update_inserts_at_the_sorted_position() {
        let mut index = FilterIndex::new();
        rebuild(&mut index, &["AT", "no", "AT+2"], "AT");
        // 中间那行开始命中，必须落在两个已有命中行之间
        index.update(1, true);
        assert_eq!(index.get(0), Some(0));
        assert_eq!(index.get(1), Some(1));
        assert_eq!(index.get(2), Some(2));
    }

    #[test]
    fn clear_marks_a_structural_change() {
        let mut index = FilterIndex::new();
        rebuild(&mut index, &["AT"], "AT");
        let epoch = index.epoch();
        index.clear();
        assert_eq!(index.len(), 0);
        assert!(index.epoch() > epoch);
        // 空表再清空不再变化
        let epoch = index.epoch();
        index.clear();
        assert_eq!(index.epoch(), epoch);
    }
}
