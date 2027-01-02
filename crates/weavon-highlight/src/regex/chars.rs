//! The characters that a part of an expression can start with.

/// A set of ASCII characters, and whether the set has another character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Chars {
    pub(super) ascii: u128,
    pub(super) wide: bool,
}

impl Chars {
    pub(super) const NONE: Chars = Chars {
        ascii: 0,
        wide: false,
    };
    pub(super) const ALL: Chars = Chars {
        ascii: u128::MAX,
        wide: true,
    };

    pub(super) fn union(self, other: Chars) -> Chars {
        Chars {
            ascii: self.ascii | other.ascii,
            wide: self.wide || other.wide,
        }
    }

    pub(super) fn disjoint(self, other: Chars) -> bool {
        self.ascii & other.ascii == 0 && !(self.wide && other.wide)
    }
}
