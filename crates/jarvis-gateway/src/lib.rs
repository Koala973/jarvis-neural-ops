//! Standalone Windows relay for Jarvis Anthropic messages.
pub mod auth;
mod policy;
mod server;
#[cfg(test)]
mod tests;
mod upstream;

pub use server::{Config, Server};
pub const MODELS: &str = "MiniMax-M4,glm-5.4,kimi-k3.1-pro";
pub fn gateway_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("storage or network I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid configuration or request")]
    Invalid,
    #[error("gateway data directory already in use")]
    Locked,
    #[error("internal gateway failure")]
    Internal,
    #[error("upstream failure")]
    Upstream,
    #[error("HTTP {0} {1}")]
    Http(u16, &'static str),
}
impl Error {
    fn status(&self) -> (u16, &'static str) {
        match self {
            Self::Http(n, s) => (*n, s),
            Self::Invalid => (400, "INVALID_REQUEST"),
            Self::Upstream => (502, "UPSTREAM_ERROR"),
            _ => (500, "INTERNAL_ERROR"),
        }
    }
}
