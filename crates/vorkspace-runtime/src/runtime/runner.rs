//! A single local runner per database, started by Send. It owns the provider
//! pipes and commits. The GUI is a replaceable reader, including during approval.
use super::{TurnInput, Update, provider};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    net::Shutdown,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use vorkspace_core::{agent::Control, bot::bridge};
mod client;
mod host;
mod protocol;
mod relay;
mod remote;
mod server;
mod snapshot;
pub use server::serve_database;
mod wire;
pub use client::{Channels, ObserveError};
pub use protocol::{ActiveRun, Feed, SavedSession};
use protocol::{Input, Output, Query, Request, Root, Start};
pub use relay::relay;
pub use remote::{Address, ConnectError, Link, Remote};
use wire::{failure, read, write};

#[derive(Clone)]
pub struct Endpoint {
    database: PathBuf,
    socket: PathBuf,
    accepting: Arc<AtomicBool>,
}
