//! Model records and the process-wide catalog cache, readable without querying a
//! provider. `catalog` fills this; transports and tool titles only read it.
use crate::kind::Kind;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    /// Concrete id behind a moving provider alias, retained for comparisons.
    #[serde(default)]
    pub alias_target: Option<String>,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub fast: bool,
    pub thinking: bool,
    pub default: bool,
    pub tiers: Vec<(String, String)>,
    /// This model offers both the standard and extended context windows.
    pub long_context: bool,
}

pub type ModelRows = Arc<[Model]>;

impl Model {
    pub(crate) fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.id.capacity()
            + self.name.capacity()
            + self.alias_target.as_ref().map_or(0, String::capacity)
            + self.default_effort.as_ref().map_or(0, String::capacity)
            + self.efforts.capacity() * std::mem::size_of::<String>()
            + self.efforts.iter().map(String::capacity).sum::<usize>()
            + self.tiers.capacity() * std::mem::size_of::<(String, String)>()
            + self
                .tiers
                .iter()
                .map(|(id, name)| id.capacity() + name.capacity())
                .sum::<usize>()
    }
}
const FRESHNESS: Duration = Duration::from_secs(300);
const CACHE_BYTES: usize = 16 * 1024 * 1024;

type Load = Arc<OnceLock<Result<ModelRows, String>>>;

struct Ready {
    rows: ModelRows,
    at: Instant,
    bytes: usize,
}

#[derive(Default)]
struct Entry {
    generation: u64,
    ready: Option<Ready>,
    loading: Option<Load>,
}

#[derive(Default)]
struct CatalogCache {
    entries: HashMap<Kind, Entry>,
}

fn cache() -> &'static Mutex<CatalogCache> {
    static CACHE: OnceLock<Mutex<CatalogCache>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

impl CatalogCache {
    fn trim(&mut self) {
        let mut bytes = self
            .entries
            .values()
            .filter_map(|entry| entry.ready.as_ref())
            .map(|ready| ready.bytes)
            .sum::<usize>();
        if bytes <= CACHE_BYTES {
            return;
        }
        let mut retained = self
            .entries
            .iter()
            .filter_map(|(key, entry)| {
                entry
                    .ready
                    .as_ref()
                    .map(|ready| (*key, ready.at, ready.bytes))
            })
            .collect::<Vec<_>>();
        retained.sort_unstable_by_key(|(_, at, _)| *at);
        for (key, _, weight) in retained {
            if bytes <= CACHE_BYTES {
                break;
            }
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.ready = None;
                bytes -= weight;
            }
        }
        self.entries.retain(|_, entry| {
            entry.generation != 0 || entry.loading.is_some() || entry.ready.is_some()
        });
    }
}

pub(crate) fn discover(
    kind: Kind,
    read: impl FnOnce() -> Result<Vec<Model>, String>,
) -> Result<ModelRows, String> {
    let key = kind;
    let (generation, loading) = {
        let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
        let entry = cache.entries.entry(key).or_default();
        if let Some(ready) = entry
            .ready
            .as_ref()
            .filter(|ready| ready.at.elapsed() < FRESHNESS)
        {
            return Ok(ready.rows.clone());
        }
        (
            entry.generation,
            entry.loading.get_or_insert_default().clone(),
        )
    };
    let result = loading.get_or_init(|| read().map(Into::into)).clone();
    let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
    let Some(entry) = cache.entries.get_mut(&key) else {
        return result;
    };
    if entry.generation != generation {
        return Err("Provider account changed while loading models".into());
    }
    if entry
        .loading
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, &loading))
    {
        entry.loading = None;
        if let Ok(rows) = &result {
            let bytes = rows.iter().map(Model::estimated_bytes).sum();
            entry.ready = (bytes <= CACHE_BYTES).then(|| Ready {
                rows: rows.clone(),
                at: Instant::now(),
                bytes,
            });
        }
        if entry.generation == 0 && entry.ready.is_none() {
            cache.entries.remove(&key);
        } else if result.is_ok() {
            cache.trim();
        }
    }
    result
}

pub fn invalidate(kind: Kind) {
    let mut cache = cache().lock().unwrap_or_else(PoisonError::into_inner);
    let entry = cache.entries.entry(kind).or_default();
    entry.generation = entry.generation.wrapping_add(1);
    entry.ready = None;
    entry.loading = None;
}

/// Generation changes whenever credentials invalidate the provider catalog.
pub fn generation(kind: Kind) -> u64 {
    cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .get(&kind)
        .map_or(0, |entry| entry.generation)
}

pub fn cached_name(kind: Kind, id: &str) -> Option<String> {
    cached_models_for(kind)?
        .iter()
        .find(|model| model.id == id)
        .map(|model| model.name.clone())
}

pub fn cached_models_for(kind: Kind) -> Option<ModelRows> {
    cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entries
        .get(&kind)?
        .ready
        .as_ref()
        .map(|ready| ready.rows.clone())
}

pub(crate) fn model(id: &str, name: &str) -> Model {
    Model {
        id: id.into(),
        name: name.into(),
        alias_target: None,
        efforts: Vec::new(),
        default_effort: None,
        fast: false,
        thinking: false,
        default: false,
        tiers: Vec::new(),
        long_context: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_catalog_display_is_scoped_and_cleared_on_invalidation() {
        let rows = discover(Kind::Claude, || Ok(vec![model("opus", "Opus test")])).unwrap();
        {
            let mut cache = cache().lock().unwrap();
            let entry = cache.entries.get_mut(&Kind::Claude).unwrap();
            entry.ready.as_mut().unwrap().at = Instant::now() - FRESHNESS;
        }
        assert!(Arc::ptr_eq(
            &cached_models_for(Kind::Claude).unwrap(),
            &rows
        ));
        invalidate(Kind::Claude);
        assert!(cached_models_for(Kind::Claude).is_none());
    }

    #[test]
    fn old_credentials_cannot_publish_a_model_catalog_after_replacement() {
        let (began, ready) = std::sync::mpsc::sync_channel(0);
        let (release, resume) = std::sync::mpsc::sync_channel(0);
        std::thread::scope(|scope| {
            let old = scope.spawn(move || {
                discover(Kind::Codex, || {
                    began.send(()).unwrap();
                    resume.recv().unwrap();
                    Ok(vec![model("old", "Old account model")])
                })
            });
            ready.recv().unwrap();
            invalidate(Kind::Codex);
            let latest =
                discover(Kind::Codex, || Ok(vec![model("new", "New account model")])).unwrap();
            release.send(()).unwrap();
            assert!(old.join().unwrap().is_err());
            assert!(Arc::ptr_eq(
                &cached_models_for(Kind::Codex).unwrap(),
                &latest
            ));
        });
    }
}
