//! The CLI owns its account and credentials. Vorkspace only starts its sign-in
//! and asks the CLI whether it is signed in.
mod login;
mod status;

pub use login::{arguments as login_arguments, authenticate};
pub use status::{status, CliStatus};
