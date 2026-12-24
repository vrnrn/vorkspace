use std::path::PathBuf;
use vorkspace_core::provider::{self, Kind};
#[derive(Clone, Debug)]
pub(super) struct Skill {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub scope: String,
    pub provider: String,
}
#[derive(Default)]
pub(super) struct Discovery {
    pub binaries: Vec<(Kind, Option<PathBuf>)>,
    pub skills: Vec<Skill>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DiscoveryPage {
    Providers,
    Skills,
}

pub(super) fn discover(page: DiscoveryPage, cwd: &str) -> Discovery {
    let mut data = Discovery::default();
    match page {
        DiscoveryPage::Providers => {
            data.binaries = Kind::ALL
                .into_iter()
                .map(|kind| (kind, provider::resolve(kind)))
                .collect();
        }
        DiscoveryPage::Skills => data.skills = skills(cwd),
    }
    data
}

fn skills(cwd: &str) -> Vec<Skill> {
    vorkspace_core::skills::list_skills(cwd.into(), None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let path = PathBuf::from(s.path);

            Skill {
                name: s.name,
                description: s.description,
                path,
                scope: s.scope,
                provider: s.source,
            }
        })
        .collect()
}
