use std::cell::Cell;

use weavon_core::{CompatMode, Context};

use super::{Cx, Peek, PeekError};
use crate::runtime::{Mode, RuntimeLimits};
use crate::tree::{Node, Stats};

/// The error when document tree conversion reaches the node limit.
pub const AST_NODE_LIMIT_MESSAGE: &str = "the Lua AST reached the node limit";
/// The error when document tree conversion reaches the string byte limit.
pub const AST_BYTE_LIMIT_MESSAGE: &str = "the Lua AST reached the string byte limit";

/// Cumulative node cap across a whole Lua script in full mode.
const FULL_CUMULATIVE_NODES: usize = 25_000_000;
/// Single-conversion node cap in full mode (bounds single-call DAG expansion).
const FULL_CALL_NODES: usize = 1_500_000;
/// Cumulative string-byte cap across a whole Lua script in full mode.
const FULL_CUMULATIVE_BYTES: usize = 256 << 20;
/// Single-conversion string-byte cap in full mode.
const FULL_CALL_BYTES: usize = 64 << 20;

/// Counts conversion work for one script, enforcing both a per-conversion cap
/// (to stop single-return DAG/string bombs via cached [`Stats`]) and a
/// cumulative cap across the entire script (large enough for multi-hook
/// book-size filter passes).
pub(crate) struct Budget {
    total_nodes: Cell<usize>,
    total_bytes: Cell<usize>,
    call_nodes: Cell<usize>,
    call_bytes: Cell<usize>,
    max_call_nodes: usize,
    max_call_bytes: usize,
    depth: Cell<usize>,
    error: Cell<Option<&'static str>>,
    pub(crate) max_table_cells: usize,
    /// Native-only option values, such as the `mathsvg` math method, need
    /// the compatibility mode of the run.
    pub(crate) compat: CompatMode,
}

impl Budget {
    pub(crate) fn new(mode: Mode, runtime: RuntimeLimits, context: &Context) -> Self {
        let limits = &context.limits;
        let (total_nodes, total_bytes, max_call_nodes, max_call_bytes) = if mode == Mode::Full {
            (
                FULL_CUMULATIVE_NODES,
                FULL_CUMULATIVE_BYTES,
                FULL_CALL_NODES,
                FULL_CALL_BYTES,
            )
        } else {
            let memory = runtime.max_memory.unwrap_or(usize::MAX);
            let call_bytes = FULL_CALL_BYTES
                .min(usize::try_from(limits.max_output_size).unwrap_or(usize::MAX))
                .min(memory);
            // Each expanded node takes more space in Rust than in Lua.
            let call_nodes = 250_000.min(memory / 128);
            (
                call_nodes.saturating_mul(10),
                call_bytes.saturating_mul(10),
                call_nodes,
                call_bytes,
            )
        };
        Self {
            total_nodes: Cell::new(total_nodes),
            total_bytes: Cell::new(total_bytes),
            call_nodes: Cell::new(max_call_nodes),
            call_bytes: Cell::new(max_call_bytes),
            max_call_nodes,
            max_call_bytes,
            depth: Cell::new(0),
            error: Cell::new(None),
            max_table_cells: limits.max_table_cells,
            compat: context.compat_mode(),
        }
    }

    fn enter(&self) {
        let depth = self.depth.get();
        if depth == 0 {
            self.call_nodes.set(self.max_call_nodes);
            self.call_bytes.set(self.max_call_bytes);
        }
        self.depth.set(depth.saturating_add(1));
    }

    fn leave(&self) {
        self.depth.set(self.depth.get().saturating_sub(1));
    }

    fn check(&self) -> Peek<()> {
        match self.error.get() {
            Some(message) => Err(PeekError::throw(message.into())),
            None => Ok(()),
        }
    }

    fn charge(&self, nodes: usize, bytes: usize) -> Peek<()> {
        self.check()?;
        crate::bridge::ensure_stack(0)?;
        let total = (
            self.total_nodes.get().checked_sub(nodes),
            self.total_bytes.get().checked_sub(bytes),
        );
        let call = if self.depth.get() > 0 {
            (
                self.call_nodes.get().checked_sub(nodes),
                self.call_bytes.get().checked_sub(bytes),
            )
        } else {
            (Some(self.call_nodes.get()), Some(self.call_bytes.get()))
        };
        match (total, call) {
            ((Some(tn), Some(tb)), (Some(cn), Some(cb))) => {
                self.total_nodes.set(tn);
                self.total_bytes.set(tb);
                self.call_nodes.set(cn);
                self.call_bytes.set(cb);
                Ok(())
            }
            ((None, _), _) | (_, (None, _)) => {
                self.error.set(Some(AST_NODE_LIMIT_MESSAGE));
                self.check()
            }
            ((Some(_), None), _) | (_, (Some(_), None)) => {
                self.error.set(Some(AST_BYTE_LIMIT_MESSAGE));
                self.check()
            }
        }
    }

    /// Checks a node's logical expanded size in `O(1)` against the per-call cap
    /// so DAG bombs (`e = Emph{e, e}`) and repeated-string bombs fail immediately
    /// without traversing shared subtrees.
    fn check_expanded(&self, stats: Stats) -> Peek<()> {
        self.check()?;
        if stats.nodes > self.max_call_nodes {
            self.error.set(Some(AST_NODE_LIMIT_MESSAGE));
            return self.check();
        }
        if stats.bytes > self.max_call_bytes {
            self.error.set(Some(AST_BYTE_LIMIT_MESSAGE));
            return self.check();
        }
        Ok(())
    }
}

pub(crate) struct ConversionScope<'a>(&'a mlua::Lua);

impl Drop for ConversionScope<'_> {
    fn drop(&mut self) {
        if let Some(budget) = self.0.app_data_ref::<Budget>() {
            budget.leave();
        }
    }
}

impl Cx<'_> {
    pub(crate) fn begin_conversion(&self) -> ConversionScope<'_> {
        if let Some(budget) = self.lua.app_data_ref::<Budget>() {
            budget.enter();
        }
        ConversionScope(self.lua)
    }

    pub(super) fn charge(&self, nodes: usize, bytes: usize) -> Peek<()> {
        self.lua
            .app_data_ref::<Budget>()
            .map_or(Ok(()), |budget| budget.charge(nodes, bytes))
    }

    pub(crate) fn check_stats(&self, stats: Stats) -> Peek<()> {
        if let Some(budget) = self.lua.app_data_ref::<Budget>() {
            budget.check_expanded(stats)?;
        }
        Ok(())
    }

    pub(crate) fn check_budget(&self) -> Peek<()> {
        self.charge(0, 0)
    }

    pub(crate) fn clone_node(&self, node: &Node) -> Peek<Node> {
        if let Some(budget) = self.lua.app_data_ref::<Budget>() {
            budget.check_expanded(node.stats())?;
            budget.charge(1, 0)?;
        }
        Ok(node.clone())
    }
}
