//! Ordered definition lists ported from `old-source/LLIST.c`.
//!
//! WinTin stores aliases, actions, substitutes, antisubstitutes, variables,
//! highlights, captures, pathdirs, and paths in singly-linked lists ordered
//! either alphabetically (`ALPHA`) or by priority then key (`PRIORITY`).

use crate::glob::glob_match;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

/// Insertion ordering mode matching `ALPHA` and `PRIORITY` in `TINTIN.h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ListMode {
    /// Sorted lexicographically by `left`.
    Alpha,
    /// Sorted lexicographically by `priority` (ascending), then `left`.
    Priority,
}

/// Single entry corresponding to `struct listnode` in `TINTIN.h`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListNode {
    pub left: String,
    pub right: String,
    pub pr: String,
}

impl ListNode {
    pub fn new(left: impl Into<String>, right: impl Into<String>, pr: impl Into<String>) -> Self {
        Self {
            left: left.into(),
            right: right.into(),
            pr: pr.into(),
        }
    }
}

/// Ordered collection faithfully modeling WinTin's `struct listnode` chains.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TinList {
    nodes: Vec<ListNode>,
    #[serde(skip)]
    revision: u64,
}

impl TinList {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            revision: 0,
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn clear(&mut self) {
        self.nodes.clear();
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn iter(&self) -> std::slice::Iter<'_, ListNode> {
        self.nodes.iter()
    }

    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, ListNode> {
        self.nodes.iter_mut()
    }

    pub fn as_slice(&self) -> &[ListNode] {
        &self.nodes
    }

    pub fn get(&self, index: usize) -> Option<&ListNode> {
        self.nodes.get(index)
    }

    pub fn get_mut(&mut self, index: usize) -> Option<&mut ListNode> {
        self.nodes.get_mut(index)
    }

    pub fn first(&self) -> Option<&ListNode> {
        self.nodes.first()
    }

    pub fn last(&self) -> Option<&ListNode> {
        self.nodes.last()
    }

    /// Insert a node preserving `mode` sort order (`insertnode_list`).
    pub fn insert(
        &mut self,
        left: impl Into<String>,
        right: impl Into<String>,
        pr: impl Into<String>,
        mode: ListMode,
    ) {
        let node = ListNode::new(left, right, pr);
        let pos = match mode {
            ListMode::Alpha => self
                .nodes
                .partition_point(|existing| existing.left.as_str() < node.left.as_str()),
            ListMode::Priority => self.nodes.partition_point(|existing| {
                match existing.pr.as_str().cmp(node.pr.as_str()) {
                    Ordering::Less => true,
                    Ordering::Equal => existing.left.as_str() < node.left.as_str(),
                    Ordering::Greater => false,
                }
            }),
        };
        self.nodes.insert(pos, node);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Replace an existing node with the exact same `left` key, or insert a new one.
    pub fn upsert(
        &mut self,
        left: impl Into<String>,
        right: impl Into<String>,
        pr: impl Into<String>,
        mode: ListMode,
    ) {
        let left = left.into();
        self.delete_exact(&left);
        self.insert(left, right, pr, mode);
    }

    /// Append a node to the tail without sorting (`addnode_list`, used for `#path`).
    pub fn push_back(
        &mut self,
        left: impl Into<String>,
        right: impl Into<String>,
        pr: impl Into<String>,
    ) {
        self.nodes.push(ListNode::new(left, right, pr));
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn pop_front(&mut self) -> Option<ListNode> {
        if self.nodes.is_empty() {
            None
        } else {
            self.revision = self.revision.wrapping_add(1);
            Some(self.nodes.remove(0))
        }
    }

    pub fn pop_back(&mut self) -> Option<ListNode> {
        let res = self.nodes.pop();
        if res.is_some() {
            self.revision = self.revision.wrapping_add(1);
        }
        res
    }

    /// Exact match lookup by `left` (`searchnode_list`).
    pub fn search_exact(&self, key: &str) -> Option<&ListNode> {
        self.nodes.iter().find(|n| n.left == key)
    }

    pub fn search_exact_mut(&mut self, key: &str) -> Option<&mut ListNode> {
        self.nodes.iter_mut().find(|n| n.left == key)
    }

    /// Prefix lookup matching `searchnode_list_begin`:
    /// `node.left` starts with `prefix` and the following byte is `' '` or end of string.
    pub fn search_begin(&self, prefix: &str, mode: ListMode) -> Option<&ListNode> {
        for node in &self.nodes {
            if let Some(rest) = node.left.strip_prefix(prefix) {
                if rest.is_empty() || rest.starts_with(' ') {
                    return Some(node);
                }
            }
            if mode == ListMode::Alpha && node.left.as_str() > prefix {
                // Early exit mirrors LLIST.c when `strncmp(node.left, prefix, len) > 0`.
                let cmp_len = prefix.len().min(node.left.len());
                if &node.left.as_bytes()[..cmp_len] > &prefix.as_bytes()[..cmp_len] {
                    return None;
                }
            }
        }
        None
    }

    /// Return all nodes whose `left` matches a WinTin glob wildcard pattern
    /// (`search_node_with_wild`).
    pub fn search_wild(&self, pattern: &str) -> Vec<&ListNode> {
        self.nodes
            .iter()
            .filter(|n| glob_match(pattern, &n.left))
            .collect()
    }

    /// Delete the first node whose `left` equals `key`. Returns `true` if deleted.
    pub fn delete_exact(&mut self, key: &str) -> bool {
        if let Some(pos) = self.nodes.iter().position(|n| n.left == key) {
            self.nodes.remove(pos);
            self.revision = self.revision.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Delete all nodes whose `left` matches `pattern`, returning the removed nodes.
    pub fn delete_wild(&mut self, pattern: &str) -> Vec<ListNode> {
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(self.nodes.len());
        for node in self.nodes.drain(..) {
            if glob_match(pattern, &node.left) {
                removed.push(node);
            } else {
                kept.push(node);
            }
        }
        self.nodes = kept;
        if !removed.is_empty() {
            self.revision = self.revision.wrapping_add(1);
        }
        removed
    }

    /// Copy the list re-sorted under `mode` (`copy_list`).
    pub fn copy_sorted(&self, mode: ListMode) -> Self {
        let mut out = Self::new();
        for node in &self.nodes {
            out.insert(node.left.clone(), node.right.clone(), node.pr.clone(), mode);
        }
        out
    }

    /// Format a node in WinTin's standard display format `{left}={right}`.
    pub fn format_node(node: &ListNode) -> String {
        format!("{{{}}}={{{}}}", node.left, node.right)
    }

    /// Format an action node in WinTin's display format `{left}={right} @ {pr}`.
    pub fn format_action_node(node: &ListNode) -> String {
        format!("{{{}}}={{{}}} @ {{{}}}", node.left, node.right, node.pr)
    }
}
