//! 环回自测：不启 Tauri、不连真实串口，用本机 TCP / UDP 驱动同一套连接逻辑。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::codec::encode_text_bytes;
use crate::event::{Notice, Notifier};
use crate::io::send_core;
use crate::net::{local_bind_addr, open_net_core, NetConfig};
use crate::state::{close_session, ConnInfo, LockExt, Session, SharedSession};

fn test_notifier() -> (Notifier, mpsc::Receiver<Notice>) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let n: Notifier = Arc::new(move |notice| {
        let _ = tx.lock_ok().send(notice);
    });
    (n, rx)
}

fn new_session() -> SharedSession {
    Arc::new(Mutex::new(Session::default()))
}

fn net_cfg(mode: &str, host: &str, port: u16) -> NetConfig {
    NetConfig {
        mode: mode.into(),
        host: host.into(),
        port,
        local_host: String::new(),
        local_port: 0,
        reply_to_source: false,
    }
}

fn local_port(info: &ConnInfo) -> u16 {
    info.local
        .as_ref()
        .expect("缺少本地地址")
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

fn recv_notice(rx: &mpsc::Receiver<Notice>, what: &str) -> Notice {
    rx.recv_timeout(Duration::from_secs(3))
        .unwrap_or_else(|e| panic!("等待 {} 超时: {}", what, e))
}

#[test]
fn tcp_server_accepts_multiple_clients() {
    let session = new_session();
    let (notifier, rx) = test_notifier();

    let info = open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
    assert!(info.waiting, "服务端初始应处于监听中");
    let port = local_port(&info);

    // 第一个客户端
    let c1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    match recv_notice(&rx, "第一个客户端接入") {
        Notice::Opened(i) => assert_eq!(i.kind, "tcp-server"),
        _ => panic!("期望 Opened"),
    }

    // 第二个客户端：监听线程必须仍然活着（回归 H1）
    let c2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    match recv_notice(&rx, "第二个客户端接入") {
        Notice::Opened(_) => {}
        _ => panic!("期望 Opened"),
    }

    // 第三个客户端：确认监听仍在
    let mut c3 = TcpStream::connect(("127.0.0.1", port)).unwrap();
    match recv_notice(&rx, "第三个客户端接入") {
        Notice::Opened(_) => {}
        _ => panic!("期望 Opened"),
    }

    // 数据应从最新客户端到达
    c3.write_all(b"hi").unwrap();
    match recv_notice(&rx, "接收数据") {
        Notice::Rx(e) => assert_eq!(e.data, b"hi"),
        _ => panic!("期望 Rx"),
    }

    // 旧客户端的读取线程应已被停止
    drop(c1);
    drop(c2);

    // 关闭会话后监听停止，新连接不再被接受
    close_session(&session);
    std::thread::sleep(Duration::from_millis(200));
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_err(),
        "关闭后端口应不再监听"
    );
}

#[test]
fn tcp_server_returns_to_waiting_after_client_leaves() {
    let session = new_session();
    let (notifier, rx) = test_notifier();

    let info = open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
    let port = local_port(&info);

    let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(recv_notice(&rx, "客户端接入"), Notice::Opened(_)));

    drop(client);
    match recv_notice(&rx, "退回监听中") {
        Notice::Waiting(i) => assert!(i.waiting),
        _ => panic!("期望 Waiting"),
    }

    // 回到监听中后仍可再次接入
    let _again = TcpStream::connect(("127.0.0.1", port)).unwrap();
    assert!(matches!(recv_notice(&rx, "再次接入"), Notice::Opened(_)));

    close_session(&session);
}

#[test]
fn tcp_client_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let session = new_session();
    let (notifier, rx) = test_notifier();
    let info = open_net_core(&session, notifier, net_cfg("tcp-client", "127.0.0.1", port))
        .unwrap();
    assert!(!info.waiting);
    assert_eq!(info.kind, "tcp-client");

    let (mut server_side, _) = listener.accept().unwrap();
    server_side
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();

    server_side.write_all(b"ping").unwrap();
    match recv_notice(&rx, "接收数据") {
        Notice::Rx(e) => assert_eq!(e.data, b"ping"),
        _ => panic!("期望 Rx"),
    }

    assert_eq!(send_core(&session, b"pong".to_vec()).unwrap(), 4);
    let mut buf = [0u8; 4];
    server_side.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");

    close_session(&session);
}

#[test]
fn tcp_client_passive_close_clears_session_info() {
    // 回归：对端关闭导致 tcp-client 被动断开时，后端必须同步清空 info。
    // 否则前端已显示「已关闭」，而退出检查 open_session_count 仍按 info.is_some()
    // 把它算作未关闭接口，弹出错误的退出确认。
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let session = new_session();
    let (notifier, rx) = test_notifier();
    open_net_core(&session, notifier, net_cfg("tcp-client", "127.0.0.1", port)).unwrap();
    let (server_side, _) = listener.accept().unwrap();

    assert!(
        session.lock_ok().info.is_some(),
        "连接建立后 info 应置位"
    );

    drop(server_side); // 对端主动关闭
    match recv_notice(&rx, "被动断开") {
        Notice::Closed(_) => {}
        _ => panic!("期望 Closed"),
    }

    // 收到 Closed 时 auto_close_hook 已先清理 info
    assert!(
        session.lock_ok().info.is_none(),
        "被动断开后 info 应清空，否则退出检查会误判"
    );
}

#[test]
fn udp_loopback_and_reply_to_source() {
    let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
    peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let peer_port = peer.local_addr().unwrap().port();

    let session = new_session();
    let (notifier, rx) = test_notifier();
    let info = open_net_core(&session, notifier, net_cfg("udp", "127.0.0.1", peer_port))
        .unwrap();
    // 端口填 0 时必须回显真实端口（回归 M7）
    assert_ne!(local_port(&info), 0);
    let local = ("127.0.0.1", local_port(&info));

    peer.send_to(b"udp-in", local).unwrap();
    match recv_notice(&rx, "UDP 接收") {
        Notice::Rx(e) => assert_eq!(e.data, b"udp-in"),
        _ => panic!("期望 Rx"),
    }

    // 默认发往配置的对端
    assert_eq!(send_core(&session, b"udp-out".to_vec()).unwrap(), 7);
    let mut buf = [0u8; 16];
    let (n, _) = peer.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"udp-out");

    close_session(&session);

    // replyToSource：数据回到最近一次发包的来源，而不是配置的对端
    let other = UdpSocket::bind("127.0.0.1:0").unwrap();
    other
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let session2 = new_session();
    let (notifier2, rx2) = test_notifier();
    let mut cfg = net_cfg("udp", "127.0.0.1", peer_port);
    cfg.reply_to_source = true;
    let info2 = open_net_core(&session2, notifier2, cfg).unwrap();
    let local2 = ("127.0.0.1", local_port(&info2));

    other.send_to(b"from-other", local2).unwrap();
    match recv_notice(&rx2, "UDP 接收") {
        Notice::Rx(e) => assert_eq!(e.data, b"from-other"),
        _ => panic!("期望 Rx"),
    }
    assert_eq!(send_core(&session2, b"reply".to_vec()).unwrap(), 5);
    let (n, _) = other.recv_from(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"reply");

    close_session(&session2);
}

/// Windows 的 COM 句柄不支持 FlushFileBuffers（ERROR_INVALID_FUNCTION = 1）。
/// 回归：写入成功、仅 flush 失败时，发送必须算成功。
struct FlushBroken {
    written: Vec<u8>,
}

impl Write for FlushBroken {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.written.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::from_raw_os_error(1))
    }
}

#[test]
fn flush_failure_is_not_a_send_failure() {
    let session = new_session();
    let store = Arc::new(Mutex::new(FlushBroken { written: Vec::new() }));
    {
        let mut s = session.lock_ok();
        s.writer = Some(Arc::new(Mutex::new(
            Box::new(StoreProbe(store.clone())) as Box<dyn Write + Send>
        )));
        s.info = Some(ConnInfo {
            kind: "serial".into(),
            label: "test".into(),
            waiting: false,
            local: None,
        });
    }

    assert_eq!(send_core(&session, b"AT\r\n".to_vec()).unwrap(), 4);
    assert_eq!(
        store.lock_ok().written.as_slice(),
        b"AT\r\n".as_slice()
    );
}

/// 把写入落到外部缓冲区，便于断言实际发出的字节
struct StoreProbe(Arc<Mutex<FlushBroken>>);

impl Write for StoreProbe {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock_ok().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.lock_ok().flush()
    }
}

#[test]
fn tcp_client_binds_requested_local_port() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // 先占一个端口再释放，确保它当前空闲
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let local_port = probe.local_addr().unwrap().port();
    drop(probe);

    let session = new_session();
    let (notifier, _rx) = test_notifier();
    let mut cfg = net_cfg("tcp-client", "127.0.0.1", port);
    cfg.local_host = "127.0.0.1".into();
    cfg.local_port = local_port;
    let info = open_net_core(&session, notifier, cfg).unwrap();

    assert!(
        info.local.as_deref().unwrap_or("").ends_with(&format!(":{}", local_port)),
        "本地端口应为 {}，实际 {:?}",
        local_port,
        info.local
    );
    // 对端确实看到了来自该端口的连接
    let (_, peer) = listener.accept().unwrap();
    assert_eq!(peer.port(), local_port);

    close_session(&session);
}

#[test]
fn local_bind_addr_defaults_by_family() {
    let v4: SocketAddr = "1.2.3.4:80".parse().unwrap();
    let v6: SocketAddr = "[::1]:80".parse().unwrap();
    assert_eq!(
        local_bind_addr(&v4, "", 0).unwrap(),
        "0.0.0.0:0".parse::<SocketAddr>().unwrap()
    );
    assert_eq!(
        local_bind_addr(&v6, "", 0).unwrap(),
        "[::]:0".parse::<SocketAddr>().unwrap()
    );
    assert_eq!(
        local_bind_addr(&v4, "127.0.0.1", 5000).unwrap(),
        "127.0.0.1:5000".parse::<SocketAddr>().unwrap()
    );
    // 地址族不一致必须报错，而不是悄悄连上
    assert!(local_bind_addr(&v4, "::1", 0).is_err());
}

#[test]
fn send_rejected_while_server_waiting() {
    let session = new_session();
    let (notifier, _rx) = test_notifier();
    open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
    let err = send_core(&session, b"x".to_vec()).unwrap_err();
    assert!(err.contains("客户端"), "实际错误: {}", err);
    close_session(&session);
}

#[test]
fn sessions_are_independent() {
    // 两个会话各自连接、互不影响；关闭其中一个不影响另一个
    let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
    let p1 = l1.local_addr().unwrap().port();
    let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
    let p2 = l2.local_addr().unwrap().port();

    let a = new_session();
    let b = new_session();
    let (na, ra) = test_notifier();
    let (nb, rb) = test_notifier();

    open_net_core(&a, na, net_cfg("tcp-client", "127.0.0.1", p1)).unwrap();
    open_net_core(&b, nb, net_cfg("tcp-client", "127.0.0.1", p2)).unwrap();

    let (mut s1, _) = l1.accept().unwrap();
    let (mut s2, _) = l2.accept().unwrap();
    s1.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    s2.set_read_timeout(Some(Duration::from_secs(3))).unwrap();

    s1.write_all(b"aaa").unwrap();
    s2.write_all(b"bbb").unwrap();
    match recv_notice(&ra, "会话 A 接收") {
        Notice::Rx(e) => assert_eq!(e.data, b"aaa"),
        _ => panic!("期望 Rx"),
    }
    match recv_notice(&rb, "会话 B 接收") {
        Notice::Rx(e) => assert_eq!(e.data, b"bbb"),
        _ => panic!("期望 Rx"),
    }

    // 关闭 A，B 仍可收发
    close_session(&a);
    assert_eq!(send_core(&b, b"pong".to_vec()).unwrap(), 4);
    let mut buf = [0u8; 4];
    s2.read_exact(&mut buf).unwrap();
    assert_eq!(&buf, b"pong");

    close_session(&b);
}

#[cfg(windows)]
#[test]
fn webview2_download_url_follows_locale() {
    let u = |l: &str| crate::webview2::url_for_locale(l);
    assert!(u("zh-CN").contains("/zh-cn/microsoft-edge/webview2/"));
    assert!(u("zh_CN").contains("/zh-cn/")); // 下划线写法
    assert!(u("zh-Hans-CN").contains("/zh-cn/")); // 三段的脚本子标签
    assert!(u("en-US").contains("/en-us/"));
    assert!(u("xx-YY").contains("/en-us/")); // 未知区域回退英文
    assert!(u("").ends_with("#download-section"));
}

#[test]
fn encode_never_emits_numeric_character_references() {
    // 回归 H4：无法映射的字符不能变成 "&#NNNN;"
    assert_eq!(encode_text_bytes("ascii", "中A"), b"?A");
    assert_eq!(encode_text_bytes("gbk", "中"), vec![0xD6, 0xD0]);
    let gbk_emoji = encode_text_bytes("gbk", "😀");
    assert_eq!(gbk_emoji, vec![b'?']);
    let gbk_mixed = encode_text_bytes("gbk", "中😀");
    assert_eq!(gbk_mixed, vec![0xD6, 0xD0, b'?']);
    assert_eq!(encode_text_bytes("utf-8", "中"), "中".as_bytes());
}
