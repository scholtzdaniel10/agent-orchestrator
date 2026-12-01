//! What can go wrong driving a screen.

/// A screen failed to start or an action failed. The text is what the agent sees.
#[derive(Debug, Clone, thiserror::Error, PartialEq, Eq)]
pub enum ScreenError {
    /// The screen could not start (no browser, no WSL, no permission).
    #[error("{0}")]
    Unavailable(String),
    /// The screen is gone.
    #[error("this screen is closed")]
    Closed,
    /// The action makes no sense here ("browser actions need a browser screen").
    #[error("{0}")]
    Unsupported(String),
    /// Bad arguments from the agent.
    #[error("{0}")]
    Invalid(String),
    /// The person is using the screen.
    #[error("{0}")]
    Person(String),
    /// The browser, the OS, or a helper failed.
    #[error("{0}")]
    Failed(String),
}

impl ScreenError {
    pub fn failed(err: impl std::fmt::Display) -> Self {
        Self::Failed(err.to_string())
    }
}

pub type ScreenResult<T> = Result<T, ScreenError>;
