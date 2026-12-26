//! 配置持久化：应用数据目录、旧配置兼容解析与原子写盘。
//!
//! 配置数据模型在 [`crate::types`]；这里只负责文件位置、解析迁移与落盘。
//! 所有外壳共用同一份 `%APPDATA%\SerialTools\serialtools.json`。

mod store;

pub(crate) use store::*;
