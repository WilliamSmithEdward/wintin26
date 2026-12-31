//! Safe native `#winmap` state and event recorder ported from `old-source/MISC.C`.
//!
//! Unlike WinTin 95 (which launched an external COM binary `Mapper.exe`),
//! WinTin26 captures `#winmap` XML events safely in-memory so users can inspect
//! room descriptions, moves, and mapper profiles in the GUI without executing
//! any untrusted external COM server.

use serde::{Deserialize, Serialize};

const MAX_MAP_BUF_LEN: usize = 9500;
const MAX_MAP_LOG_ENTRIES: usize = 500;

/// Recorded mapper event emitted by `#winmap` or speedwalk moves while mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapEvent {
    pub command: String,
}

/// In-memory `#winmap` state corresponding to `mapping`, `mapmarked`, and `mapbuf` in `MISC.C`.
#[derive(Debug, Clone, Default)]
pub struct MapperState {
    pub active: bool,
    pub marked: bool,
    pub room_buffer: String,
    pub profile: String,
    pub events: Vec<MapEvent>,
}

impl MapperState {
    pub fn record_event(&mut self, xml_cmd: impl Into<String>) {
        if self.events.len() >= MAX_MAP_LOG_ENTRIES {
            self.events.remove(0);
        }
        self.events.push(MapEvent {
            command: xml_cmd.into(),
        });
    }

    pub fn start(&mut self) {
        self.active = true;
        self.marked = false;
        self.room_buffer = "<room>".to_string();
        self.record_event("<mapon/>");
    }

    pub fn stop(&mut self) {
        self.active = false;
        self.marked = false;
        self.record_event("<mapoff/>");
    }

    pub fn mark(&mut self) {
        if self.active {
            self.marked = true;
        }
    }

    pub fn block(&mut self) {
        if self.active {
            self.record_event("<block/>");
        }
    }

    pub fn clear(&mut self) {
        if self.active {
            self.room_buffer = "<room>".to_string();
            self.marked = false;
            self.record_event("<clear/>");
        }
    }

    pub fn send(&mut self, raw: &str) {
        if self.active {
            self.record_event(raw.to_string());
        }
    }

    pub fn set_profile(&mut self, name: &str) {
        if self.active {
            self.profile = name.to_string();
            self.record_event(format!("<profile>{name}</profile>"));
        }
    }

    pub fn record_move(&mut self, full_dir: &str) {
        if self.active {
            self.record_event(format!("<move>{full_dir}</move>"));
        }
    }

    /// Capture a sanitized MUD line into the pending `<room>` buffer (`MAIN.C::do_one_line`).
    pub fn capture_line(&mut self, plain_line: &str) {
        if !self.active || self.room_buffer.len() + plain_line.len() >= MAX_MAP_BUF_LEN {
            return;
        }
        for ch in plain_line.chars() {
            match ch {
                '<' | '>' | '&' | '\r' | '\n' => self.room_buffer.push(' '),
                other => self.room_buffer.push(other),
            }
        }
        self.room_buffer.push_str("\r\n");
    }

    /// Flush the captured room buffer on `#winmap prompt` (`MISC.C::winmap_command`).
    pub fn flush_prompt(&mut self) {
        if !self.active {
            return;
        }
        if self.marked && self.room_buffer.len() < MAX_MAP_BUF_LEN {
            let mut payload = std::mem::take(&mut self.room_buffer);
            payload.push_str("</room>");
            self.record_event(payload);
        }
        self.room_buffer = "<room>".to_string();
        self.marked = false;
    }
}
