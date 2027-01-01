//! `wintin-core` — Faithful, memory-safe Rust port of the WinTin 95 / TinTin++ MUD client engine.

pub mod action;
pub mod ansi;
pub mod bpp;
pub mod config;
pub mod engine;
pub mod files;
pub mod glob;
pub mod help;
pub mod highlight;
pub mod ivars;
pub mod list;
pub mod mapper;
pub mod msp;
pub mod parser_args;
pub mod screen;
pub mod search;
pub mod session;
pub mod telnet;
pub mod variable;

pub use config::EngineConfig;
pub use engine::{EngineEvent, OutputWindow, WinTinEngine, WIN_DEBUG, WIN_INPUT, WIN_MAIN};
pub use list::{ListMode, ListNode, TinList};
pub use screen::{ScreenBuffer, ScreenLine, SearchMatch, SeekOrigin};
pub use session::{CommonLists, Session};
pub use telnet::{NetMessage, TcpTransport, TelnetCodec, TelnetEvent};
