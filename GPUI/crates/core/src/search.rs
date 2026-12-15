//! 日志搜索：查询编译、行匹配与高亮分段。
//!
//! 纯逻辑、零 UI 依赖，可单测。语义与 Tauri2 `ui-react/src/components/LogPanel.tsx`
//! 的 `searchRe` / `matchLine` / `highlight` 一致：
//!
//! - 查询先 `trim`，空串表示**不搜索**（不过滤、不高亮）；
//! - 普通文本模式把查询整体转义，正则模式原样编译；
//! - 全字匹配包一层 `\b(?:…)\b`；
//! - 不区分大小写时用 `case_insensitive`，与 TS 的 `gi` 一致；
//! - **非法正则不报错**：退化为「无匹配」（`is_invalid()` 供界面提示），
//!   参照实现里 `new RegExp` 抛异常后 `searchRe` 为 `undefined`，同样什么都不匹配。

use std::ops::Range;

use regex::{Regex, RegexBuilder};

/// 搜索选项：对应搜索框右侧的三个开关。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    /// 区分大小写（`Aa`）
    pub case_sensitive: bool,
    /// 全字匹配（`ab`）
    pub whole_word: bool,
    /// 按正则解释查询（`.*`）
    pub regex: bool,
}

impl SearchOptions {
    /// 只改一个开关，其余保持。
    pub fn toggled(mut self, which: SearchFlag) -> Self {
        match which {
            SearchFlag::CaseSensitive => self.case_sensitive = !self.case_sensitive,
            SearchFlag::WholeWord => self.whole_word = !self.whole_word,
            SearchFlag::Regex => self.regex = !self.regex,
        }
        self
    }
}

/// 可以被单独切换的搜索开关。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFlag {
    CaseSensitive,
    WholeWord,
    Regex,
}

/// 编译好的查询。
#[derive(Clone, Debug, Default)]
pub struct SearchQuery {
    /// `None` 表示不搜索（空查询或非法正则）
    matcher: Option<Regex>,
    /// 正则模式下的非法表达式
    invalid: bool,
}

impl SearchQuery {
    /// 按选项编译查询。空查询与非法正则都得到「不搜索」的查询。
    pub fn new(raw: &str, opts: SearchOptions) -> Self {
        let query = raw.trim();
        if query.is_empty() {
            return Self::default();
        }

        let mut source = if opts.regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        if opts.whole_word {
            source = format!(r"\b(?:{source})\b");
        }

        match RegexBuilder::new(&source)
            .case_insensitive(!opts.case_sensitive)
            .build()
        {
            Ok(re) => Self {
                matcher: Some(re),
                invalid: false,
            },
            Err(_) => Self {
                matcher: None,
                invalid: true,
            },
        }
    }

    /// 是否真的在搜索（查询非空且正则可编译）。
    pub fn is_active(&self) -> bool {
        self.matcher.is_some()
    }

    /// 正则模式下的表达式非法。
    pub fn is_invalid(&self) -> bool {
        self.invalid
    }

    /// 该行是否命中。
    ///
    /// 不搜索时恒为 `true`，与参照实现 `matchLine` 相同——过滤逻辑因此无需额外判空。
    pub fn is_match(&self, text: &str) -> bool {
        match self.matcher.as_ref() {
            Some(re) => re.is_match(text),
            None => true,
        }
    }

    /// 全部命中区间（字节下标，已保证落在 UTF-8 字符边界上）。
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        let Some(re) = self.matcher.as_ref() else {
            return Vec::new();
        };
        re.find_iter(text)
            .filter(|m| !m.is_empty())
            .filter(|m| text.is_char_boundary(m.start()) && text.is_char_boundary(m.end()))
            .map(|m| m.start()..m.end())
            .collect()
    }

    /// 把文本切成 `(是否命中, 片段)` 的交替序列，供高亮渲染直接使用。
    ///
    /// 不搜索时返回单个未命中片段（空串返回空表）。
    pub fn runs(&self, text: &str) -> Vec<(bool, String)> {
        let ranges = self.ranges(text);
        let mut out = Vec::with_capacity(ranges.len() * 2 + 1);
        let mut last = 0;
        for range in ranges {
            if range.start > last {
                out.push((false, text[last..range.start].to_string()));
            }
            out.push((true, text[range.start..range.end].to_string()));
            last = range.end;
        }
        if last < text.len() {
            out.push((false, text[last..].to_string()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(raw: &str) -> SearchQuery {
        SearchQuery::new(raw, SearchOptions::default())
    }

    fn opts(raw: &str, case_sensitive: bool, whole_word: bool, regex: bool) -> SearchQuery {
        SearchQuery::new(
            raw,
            SearchOptions {
                case_sensitive,
                whole_word,
                regex,
            },
        )
    }

    #[test]
    fn empty_query_is_inactive() {
        let query = q("   ");
        assert!(!query.is_active());
        assert!(!query.is_invalid());
        // 不搜索时不过滤任何行
        assert!(query.is_match("anything"));
        assert!(query.ranges("anything").is_empty());
        // 高亮分段退化为单个未命中片段，空串则没有片段
        assert_eq!(query.runs("abc"), vec![(false, "abc".to_string())]);
        assert!(query.runs("").is_empty());
    }

    #[test]
    fn literal_query_ignores_case_by_default() {
        let query = q("at");
        assert!(query.is_active());
        assert!(query.is_match("AT+RESET"));
        assert!(query.is_match("at+reset"));
        assert!(!query.is_match("hello"));
    }

    #[test]
    fn case_sensitive_flag_is_respected() {
        let query = opts("AT", true, false, false);
        assert!(query.is_match("AT+RESET"));
        assert!(!query.is_match("at+reset"));
    }

    #[test]
    fn literal_query_escapes_regex_metacharacters() {
        // 普通文本模式：`.` 只匹配字面的点，不当通配符
        let query = q("1.5");
        assert!(query.is_match("v1.5"));
        assert!(!query.is_match("v1x5"));
    }

    #[test]
    fn whole_word_requires_word_boundaries() {
        let query = opts("cat", false, true, false);
        assert!(query.is_match("a cat sat"));
        assert!(!query.is_match("concatenate"));
    }

    #[test]
    fn regex_mode_compiles_pattern_as_is() {
        let query = opts(r"0x[0-9A-F]{2}", false, false, true);
        assert!(query.is_active());
        assert!(query.is_match("frame 0x1A ok"));
        assert!(!query.is_match("frame 1A ok"));
    }

    #[test]
    fn invalid_regex_degrades_to_no_match() {
        let query = opts("([", false, false, true);
        assert!(!query.is_active());
        assert!(query.is_invalid());
        // 与参照实现一致：非法正则时什么都不匹配，也不提示成普通搜索
        assert!(query.is_match("(["));
        assert!(query.ranges("([").is_empty());
    }

    #[test]
    fn ranges_cover_every_hit() {
        let query = q("ab");
        assert_eq!(query.ranges("ab-ab-ab"), vec![0..2, 3..5, 6..8]);
        assert_eq!(query.ranges("ABab"), vec![0..2, 2..4]);
        assert!(query.ranges("no hit").is_empty());
    }

    #[test]
    fn ranges_are_char_boundary_safe() {
        // 中文按字符边界切分，不会切出半个字节
        let query = q("日志");
        let ranges = query.ranges("接收日志正常");
        assert_eq!(ranges.len(), 1);
        let text = "接收日志正常";
        assert_eq!(&text[ranges[0].clone()], "日志");
    }

    #[test]
    fn runs_alternate_between_plain_and_hit() {
        let query = q("at");
        let runs = query.runs("AT+RESET");
        assert_eq!(
            runs,
            vec![(true, "AT".to_string()), (false, "+RESET".to_string()),]
        );
    }

    #[test]
    fn runs_without_hits_return_single_plain_segment() {
        let query = q("zzz");
        assert_eq!(
            query.runs("AT+RESET"),
            vec![(false, "AT+RESET".to_string())]
        );
    }

    #[test]
    fn toggled_flips_exactly_one_flag() {
        let base = SearchOptions::default();
        let next = base.toggled(SearchFlag::WholeWord);
        assert!(next.whole_word);
        assert!(!next.case_sensitive);
        assert!(!next.regex);
        assert!(!next.toggled(SearchFlag::WholeWord).whole_word);
    }
}
