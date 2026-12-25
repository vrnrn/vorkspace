//! The CLI owns its account and credentials. Vorkspace only starts its sign-in.
mod login;

pub use login::{arguments as login_arguments, authenticate};
