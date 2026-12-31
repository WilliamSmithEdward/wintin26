//! BPP Smart Client protocol parser ported from `old-source/packet.cpp`.
//!
//! Fixes the original C++ bugs in `packet.cpp`:
//! - `for(i = 0; i < iMax; i--)` infinite loop in `CService` copy constructor / `operator=`.
//! - `Commands[i].AddToPopup(&PopupMenu, iCmd)` passing bitmask instead of command index `i`.
//! - `CEnhString::Replace` missing `repl` insertion and wrong slice length!

use serde::{Deserialize, Serialize};

/// A contextual command attached to a BPP service (e.g. `Wear` -> `Wear $1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BppCommand {
    pub name: String,
    pub template: String,
}

impl BppCommand {
    /// Format command substituting `$1` (target reference) and `$2` (target description).
    pub fn format(&self, target_ref: &str, target_desc: &str) -> String {
        self.template
            .replace("$1", target_ref)
            .replace("$2", target_desc)
    }
}

/// An item within a BPP service (e.g. an inventory item or online player).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BppContent {
    pub description: String,
    pub reference: String,
    /// Bitmask indicating which `BppService::commands` indices apply to this item.
    pub command_mask: u32,
}

/// A service tab in the Smart Client window (e.g. Inventory, Equipment, Players).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BppService {
    pub name: String,
    pub commands: Vec<BppCommand>,
    pub contents: Vec<BppContent>,
}

impl BppService {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            commands: Vec::new(),
            contents: Vec::new(),
        }
    }

    /// Return the commands enabled for the item at `item_index` via its bitmask.
    pub fn commands_for_item(&self, item_index: usize) -> Vec<(usize, &BppCommand)> {
        let Some(item) = self.contents.get(item_index) else {
            return Vec::new();
        };
        self.commands
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx < 32 && (item.command_mask & (1u32 << idx)) != 0)
            .collect()
    }
}

/// Complete BPP Smart Client state for a session (`CMud` in `packet.h`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BppMudState {
    pub services: Vec<BppService>,
}

impl BppMudState {
    pub fn find_service_mut(&mut self, name: &str) -> Option<&mut BppService> {
        self.services.iter_mut().find(|s| s.name == name)
    }

    pub fn parse_block(&mut self, lines: &[String]) -> bool {
        let Some(header) = lines.first() else {
            return false;
        };
        if header.starts_with("Config") {
            self.parse_config_block(&lines[1..])
        } else if header.starts_with("Content") {
            self.parse_content_block(&lines[1..])
        } else if header.starts_with("Update") {
            self.parse_update_block(&lines[1..])
        } else {
            false
        }
    }

    fn parse_config_block(&mut self, block: &[String]) -> bool {
        let mut idx = 0usize;
        let num_services: usize = block.get(idx).and_then(|s| s.parse().ok()).unwrap_or(0);
        idx += 1;

        for _ in 0..num_services {
            let Some(service_name) = block.get(idx) else {
                break;
            };
            let Some(num_cmds_str) = block.get(idx + 1) else {
                break;
            };
            idx += 2;

            let num_cmds: usize = num_cmds_str.parse().unwrap_or(0);
            self.services.retain(|s| s.name != *service_name);
            let mut service = BppService::new(service_name.clone());

            for _ in 0..num_cmds {
                if idx + 1 >= block.len() {
                    break;
                }
                service.commands.push(BppCommand {
                    name: block[idx].clone(),
                    template: block[idx + 1].clone(),
                });
                idx += 2;
            }
            self.services.push(service);
        }
        true
    }

    fn parse_content_block(&mut self, block: &[String]) -> bool {
        let Some(service_name) = block.first() else {
            return false;
        };
        let Some(service) = self.find_service_mut(service_name) else {
            return false;
        };
        service.contents.clear();

        let num_items: usize = block.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
        let mut idx = 2usize;
        for _ in 0..num_items {
            if idx + 2 >= block.len() {
                break;
            }
            service.contents.push(BppContent {
                description: block[idx].clone(),
                reference: block[idx + 1].clone(),
                command_mask: block[idx + 2].parse().unwrap_or(0),
            });
            idx += 3;
        }
        true
    }

    fn parse_update_block(&mut self, block: &[String]) -> bool {
        let Some(service_name) = block.first() else {
            return false;
        };
        let Some(op) = block.get(1) else {
            return false;
        };
        let Some(service) = self.find_service_mut(service_name) else {
            return false;
        };

        if op.starts_with("Insert") && block.len() >= 7 {
            let pos: isize = block[2].parse().unwrap_or(-1);
            let prev_ref = &block[3];
            let item = BppContent {
                description: block[4].clone(),
                reference: block[5].clone(),
                command_mask: block[6].parse().unwrap_or(0),
            };
            if pos < 0 {
                service.contents.push(item);
                return true;
            }
            let pos = pos as usize;
            if let Some(existing) = service.contents.get(pos) {
                if existing.reference == *prev_ref {
                    service.contents.insert(pos, item);
                    return true;
                }
            }
            false
        } else if op.starts_with("Delete") && block.len() >= 4 {
            let pos: usize = match block[2].parse() {
                Ok(p) => p,
                Err(_) => return false,
            };
            let prev_ref = &block[3];
            if let Some(existing) = service.contents.get(pos) {
                if existing.reference == *prev_ref {
                    service.contents.remove(pos);
                    return true;
                }
            }
            false
        } else {
            false
        }
    }
}
