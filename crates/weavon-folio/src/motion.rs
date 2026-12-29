/// A bounded rendition of a command event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum Motion {
    /// Folio wakes up on the thread.
    Welcome,
    /// A single conversion.
    Convert,
    /// A build with multiple steps.
    Build,
    /// Wait for another change.
    Wait,
    /// A watched file changed.
    Change,
    /// A successful step.
    Success,
    /// A failed step.
    Failure,
}

const WIDTH: usize = 20;
const HEIGHT: usize = 12;
const TICKS: usize = 16;
