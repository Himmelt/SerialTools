//! 列出本机可绑定的 IP 地址（供「本地 IP」下拉用）。
//!
//! 只保留能直接 `bind` 的地址：
//! - 跳过 0.0.0.0 / ::（未指定地址）与广播地址；
//! - 跳过 IPv6 链路本地地址（fe80::/10，带 zone id，`IpAddr` 解析不了）。
//!
//! 地址族与远端不一致时仍由 `net` 模块校验（报「地址族不一致」），这里不做过滤。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// 地址是否可以作为本地绑定地址。
pub fn is_bindable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            // 169.254.0.0/16 是 APIPA 自动地址（Windows 内部伪网卡上的占位地址），
            // 对外没有意义，不列进候选
            !v4.is_unspecified() && !v4.is_broadcast() && !v4.is_link_local()
        }
        IpAddr::V6(v6) => {
            if v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            // fe80::/10 链路本地地址带 zone id（%12），`IpAddr` 解析不了
            (v6.segments()[0] & 0xffc0) != 0xfe80
        }
    }
}

/// 列出本机网卡上的 IP 地址：IPv4 在前、IPv6 在后，各自按数值排序。
pub fn local_ips() -> Vec<String> {
    let mut v4: Vec<Ipv4Addr> = Vec::new();
    let mut v6: Vec<Ipv6Addr> = Vec::new();
    for iface in if_addrs::get_if_addrs().unwrap_or_default() {
        match iface.ip() {
            IpAddr::V4(ip) if is_bindable(IpAddr::V4(ip)) => v4.push(ip),
            IpAddr::V6(ip) if is_bindable(IpAddr::V6(ip)) => v6.push(ip),
            _ => {}
        }
    }
    v4.sort();
    v6.sort();
    v4.dedup();
    v6.dedup();
    v4.into_iter()
        .map(|ip| ip.to_string())
        .chain(v6.into_iter().map(|ip| ip.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{is_bindable, local_ips};
    use std::net::IpAddr;

    #[test]
    fn skips_unspecified_and_broadcast() {
        assert!(!is_bindable("0.0.0.0".parse::<IpAddr>().unwrap()));
        assert!(!is_bindable("255.255.255.255".parse::<IpAddr>().unwrap()));
        assert!(!is_bindable("::".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn keeps_usable_addresses() {
        assert!(is_bindable("127.0.0.1".parse::<IpAddr>().unwrap()));
        assert!(is_bindable("192.168.1.10".parse::<IpAddr>().unwrap()));
        assert!(is_bindable("::1".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn skips_link_local_and_multicast_v6() {
        // fe80::/10 链路本地地址带 zone id，IpAddr 解析不了
        assert!(!is_bindable("fe80::1".parse::<IpAddr>().unwrap()));
        assert!(!is_bindable("ff02::1".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn skips_apipa_ipv4() {
        // 169.254.0.0/16 自动地址（Windows 内部伪网卡上的占位地址）
        assert!(!is_bindable("169.254.112.154".parse::<IpAddr>().unwrap()));
    }

    #[test]
    fn listed_addresses_are_all_bindable() {
        for ip in local_ips() {
            let parsed = ip.parse::<IpAddr>().expect("列出的地址都能被 IpAddr 解析");
            assert!(is_bindable(parsed), "{ip}");
        }
        // 带 --nocapture 跑能看到本机实际的候选列表
        println!("本机地址：{:?}", local_ips());
    }
}
