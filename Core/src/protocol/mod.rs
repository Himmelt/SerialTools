//! 协议与接收流水线：断帧、编解码、十六进制、行缓冲、搜索、事件与 IO 抽象。

pub mod codec;
pub mod event;
pub mod frame;
pub mod hex;
pub mod io;
pub mod lines;
pub mod search;
pub mod state;
