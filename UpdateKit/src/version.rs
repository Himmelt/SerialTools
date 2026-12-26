//! 语义化版本比较：支持 `v` 前缀、`-prerelease` 与 `+build`。

/// 语义化版本：`major.minor.patch[-prerelease][+build]`（构建元数据不参与比较）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// 预发布标识（点号分段，空表示正式版）。
    pub pre: Vec<String>,
}

impl Version {
    pub fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        self.major
            .cmp(&other.major)
            .then(self.minor.cmp(&other.minor))
            .then(self.patch.cmp(&other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (a, b) in self.pre.iter().zip(other.pre.iter()) {
                        if a == b {
                            continue;
                        }
                        return match (a.parse::<u64>().ok(), b.parse::<u64>().ok()) {
                            (Some(x), Some(y)) => x.cmp(&y),
                            (Some(_), None) => Ordering::Less,
                            (None, Some(_)) => Ordering::Greater,
                            (None, None) => a.cmp(b),
                        };
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 解析语义化版本；支持 `v` 前缀、`-beta.1` 预发布号与 `+build` 构建号。
pub fn parse_version(s: &str) -> Option<Version> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    if s.is_empty() {
        return None;
    }
    let without_build = match s.split_once('+') {
        Some((head, build)) => {
            if build.is_empty() || build.chars().any(|c| c.is_whitespace()) {
                return None;
            }
            head
        }
        None => s,
    };
    let (core, pre_raw) = match without_build.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre_raw {
        None => Vec::new(),
        Some(pre) => {
            if pre.is_empty() {
                return None;
            }
            let mut ids = Vec::new();
            for id in pre.split('.') {
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return None;
                }
                ids.push(id.to_string());
            }
            ids
        }
    };
    Some(Version {
        major,
        minor,
        patch,
        pre,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parse_and_compare() {
        assert_eq!(parse_version("v1.2.3").unwrap().major, 1);
        assert_eq!(parse_version("0.1.0").unwrap().patch, 0);
        assert!(parse_version("v1.2").is_none());
        assert!(parse_version("v1.2.3.4").is_none());
        assert!(parse_version("v1.2.3-").is_none());
        assert!(parse_version("").is_none());

        let pre = parse_version("v1.2.3-beta.1").unwrap();
        let stable = parse_version("1.2.3").unwrap();
        assert!(pre < stable);
        assert_eq!(parse_version("1.2.3+build.5"), Some(stable.clone()));
        assert!(parse_version("1.2.3-beta.2") > parse_version("1.2.3-beta.1"));
        assert!(parse_version("1.2.3-beta.1") > parse_version("1.2.3-alpha.9"));
        assert!(parse_version("1.2.3-rc.1") > parse_version("1.2.3-beta.9"));
        assert!(parse_version("1.2.3-beta") < parse_version("1.2.3-beta.1"));
        assert!(parse_version("1.2.4-beta.1") > parse_version("1.2.3"));
        assert!(parse_version("1.10.0") > parse_version("1.9.9"));
    }
}
