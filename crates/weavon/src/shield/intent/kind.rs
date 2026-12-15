/// What an instruction in a text tells an AI model to do. `build.rs` also
/// reads this file, and packs the kind of each pattern as its index here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Override,
    Exfiltration,
    Covert,
    Manipulation,
    Command,
    AddressAi,
    RoleToken,
    RoleCue,
    Weak,
    Compound,
}
