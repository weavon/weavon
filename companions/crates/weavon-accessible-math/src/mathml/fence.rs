use super::MathNode;
use crate::symbols::Class;

#[derive(Debug, Default)]
pub(super) struct Level {
    pub(super) open: Option<usize>,
    bars: Vec<(char, Vec<usize>)>,
}

impl Level {
    pub(super) fn add_bar(&mut self, bar: char, index: usize) {
        match self.bars.iter_mut().find(|(other, _)| *other == bar) {
            Some((_, positions)) => positions.push(index),
            None => self.bars.push((bar, vec![index])),
        }
    }

    pub(super) fn last_bar(&self, bar: char) -> Option<usize> {
        let (_, positions) = self.bars.iter().find(|(other, _)| *other == bar)?;
        positions.last().copied()
    }

    pub(super) fn truncate(&mut self, start: usize) {
        for (_, positions) in &mut self.bars {
            let length = positions.partition_point(|index| *index < start);
            positions.truncate(length);
        }
    }
}

#[derive(Debug, Default)]
pub(super) struct Levels {
    outer: Vec<Level>,
    pub(super) current: Level,
}

impl Levels {
    pub(super) fn enter(&mut self, open: usize) {
        let level = Level {
            open: Some(open),
            bars: Vec::new(),
        };
        self.outer.push(std::mem::replace(&mut self.current, level));
    }

    pub(super) fn leave(&mut self) -> Level {
        let outer = self.outer.pop().unwrap_or_default();
        std::mem::replace(&mut self.current, outer)
    }

    pub(super) fn reenter(&mut self, level: Level) {
        let outer = std::mem::replace(&mut self.current, level);
        if self.current.open.is_some() {
            self.outer.push(outer);
        }
    }
}

pub(crate) fn next_bars(nodes: &[MathNode]) -> Vec<Option<usize>> {
    let mut levels = Levels::default();
    let mut next = vec![None; nodes.len()];
    for ((index, node), next) in nodes.iter().enumerate().zip(&mut next).rev() {
        match (node.operator_class(), node.operator_char()) {
            (Some(Class::Close), _) => levels.enter(index),
            (Some(Class::Open), _) => {
                levels.leave();
            }
            (Some(Class::Fence), Some(bar)) => {
                *next = levels.current.last_bar(bar);
                levels.current.add_bar(bar, index);
            }
            _ => {}
        }
    }
    next
}
