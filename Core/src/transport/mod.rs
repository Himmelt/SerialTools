//! 传输层：串口、TCP/UDP、本地地址与端口发现，以及对外的 [`registry`] 门面。

pub mod local_ip;
pub mod net;
pub mod registry;
pub mod serial;
pub mod win_ports;
