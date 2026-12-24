use std::path::PathBuf;
use vorkspace_core::provider::{self, Kind};
#[derive(Default)]
pub(super) struct Discovery {
    pub binaries: Vec<(Kind, Option<PathBuf>)>,
}

pub(super) fn discover() -> Discovery {
    Discovery {
        binaries: Kind::ALL
            .into_iter()
            .map(|kind| (kind, provider::resolve(kind)))
            .collect(),
    }
}
