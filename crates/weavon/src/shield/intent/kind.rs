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
