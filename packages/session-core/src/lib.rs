#![doc = include_str!("../README.md")]
pub mod heartbeat;
pub mod heartbeat_toggle;
pub mod letters;
pub mod orchestrator;
pub mod orchestrator_toggle;
pub mod pre_tool;
pub mod project_root;
mod sha256;

/// Session harness with its own toggle state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Harness {
    Claude,
    Antigravity,
}

impl Harness {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }

    #[must_use]
    pub fn state_dir(self, home: &std::path::Path) -> std::path::PathBuf {
        let root = home.join(".local/state/superloop-tools/hook");
        match self {
            Self::Claude => root,
            Self::Antigravity => root.join("antigravity"),
        }
    }
}

/// Redacted toggle failure; callers retain their existing runtime diagnostics.
#[derive(Clone, Copy, Debug)]
pub struct ToggleError;
