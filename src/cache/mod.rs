//! Process-local caches.
//!
//! Moka provides bounded capacity, TTL and single-flight `get_with` semantics.
//! Keys include the index version, model, dimensions and prompt version so a
//! re-index or prompt change makes stale entries unreachable immediately.

use std::{
    hash::Hash,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use moka::future::Cache;

use crate::{rag::ChatAnswer, retrieval::RetrievalResult};

pub struct AppCache<K, V> {
    cache: Cache<K, V>,
    hits: AtomicU64,
    misses: AtomicU64,
    inserts: AtomicU64,
}

impl<K, V> AppCache<K, V>
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
    V: Clone + Send + Sync + 'static,
{
    pub fn new(max_capacity: u64, ttl: Duration) -> Self {
        let cache = Cache::builder()
            .max_capacity(max_capacity.max(1))
            .time_to_live(ttl)
            .build();
        Self {
            cache,
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            inserts: AtomicU64::new(0),
        }
    }

    pub async fn get(&self, key: &K) -> Option<V> {
        let value = self.cache.get(key).await;
        if value.is_some() {
            self.hits.fetch_add(1, Ordering::Relaxed);
        } else {
            self.misses.fetch_add(1, Ordering::Relaxed);
        }
        value
    }

    pub async fn insert(&self, key: K, value: V) {
        self.inserts.fetch_add(1, Ordering::Relaxed);
        self.cache.insert(key, value).await;
    }

    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            inserts: self.inserts.load(Ordering::Relaxed),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub inserts: u64,
}

pub struct Caches {
    pub embeddings: AppCache<String, Vec<f32>>,
    pub retrieval: AppCache<String, Arc<RetrievalResult>>,
    pub responses: AppCache<String, Arc<ChatAnswer>>,
}

impl Caches {
    pub fn new(max_entries: u64, retrieval_ttl_secs: u64, response_ttl_secs: u64) -> Self {
        Self {
            embeddings: AppCache::new(max_entries, Duration::from_secs(30 * 24 * 60 * 60)),
            retrieval: AppCache::new(max_entries, Duration::from_secs(retrieval_ttl_secs.max(1))),
            responses: AppCache::new(max_entries, Duration::from_secs(response_ttl_secs.max(1))),
        }
    }

    pub fn stats(&self) -> CacheStats {
        let embeddings = self.embeddings.stats();
        let retrieval = self.retrieval.stats();
        let responses = self.responses.stats();
        CacheStats {
            hits: embeddings.hits + retrieval.hits + responses.hits,
            misses: embeddings.misses + retrieval.misses + responses.misses,
            inserts: embeddings.inserts + retrieval.inserts + responses.inserts,
        }
    }
}
