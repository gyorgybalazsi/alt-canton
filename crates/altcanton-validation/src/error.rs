use std::fmt;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum RejectionReason {
    Inconsistent(String),
    Unauthorized(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Rejection {
    pub reason: RejectionReason,
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.reason {
            RejectionReason::Inconsistent(d) => write!(f, "inconsistent: {d}"),
            RejectionReason::Unauthorized(d) => write!(f, "unauthorized: {d}"),
        }
    }
}
