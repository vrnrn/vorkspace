//! The CLI owns credentials. Vorkspace reads display details on demand.
mod identity;
mod login;

pub use identity::{read, Identity};
pub use login::{arguments as login_arguments, authenticate};
pub const PROVIDERS: [crate::kind::Kind; 2] = [crate::kind::Kind::Claude, crate::kind::Kind::Codex];
