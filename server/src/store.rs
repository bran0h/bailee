//! In-memory message store with a capacity limit and a live event feed.

use std::collections::{HashMap, VecDeque};

use bytes::Bytes;
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::Serialize;
use tokio::sync::broadcast;

use crate::mail::{self, Mailbox};

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub id: String,
    pub received_at: DateTime<Utc>,
    pub envelope_from: String,
    pub envelope_to: Vec<String>,
    pub subject: Option<String>,
    pub from: Vec<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub date: Option<String>,
    pub snippet: String,
    pub size: usize,
    pub attachments: usize,
    pub has_html: bool,
    pub has_text: bool,
    pub read: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Created { message: Summary },
    Deleted { ids: Vec<String> },
    Updated { message: Summary },
    Cleared,
}

struct Entry {
    summary: Summary,
    raw: Bytes,
    search: String,
}

#[derive(Default)]
struct Inner {
    /// Oldest first.
    order: VecDeque<String>,
    map: HashMap<String, Entry>,
}

pub struct Store {
    inner: RwLock<Inner>,
    max: usize,
    events: broadcast::Sender<Event>,
}

pub struct Page {
    pub total: usize,
    pub unread: usize,
    pub items: Vec<Summary>,
}

impl Store {
    pub fn new(max: usize) -> Self {
        let (events, _) = broadcast::channel(1024);
        Self {
            inner: RwLock::new(Inner::default()),
            max: max.max(1),
            events,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn emit(&self, e: Event) {
        // No receivers is fine.
        let _ = self.events.send(e);
    }

    pub fn insert(&self, envelope_from: String, envelope_to: Vec<String>, raw: Bytes) -> String {
        let ov = mail::overview(&raw);
        let id = uuid::Uuid::now_v7().simple().to_string();
        let mut search = ov.search_text();
        search.push(' ');
        search.push_str(&envelope_from.to_lowercase());
        for r in &envelope_to {
            search.push(' ');
            search.push_str(&r.to_lowercase());
        }

        let summary = Summary {
            id: id.clone(),
            received_at: Utc::now(),
            envelope_from,
            envelope_to,
            subject: ov.subject,
            from: ov.from,
            to: ov.to,
            cc: ov.cc,
            date: ov.date,
            snippet: ov.snippet,
            size: raw.len(),
            attachments: ov.attachments,
            has_html: ov.has_html,
            has_text: ov.has_text,
            read: false,
        };

        let evicted = {
            let mut inner = self.inner.write();
            inner.order.push_back(id.clone());
            inner.map.insert(
                id.clone(),
                Entry {
                    summary: summary.clone(),
                    raw,
                    search,
                },
            );
            let mut evicted = Vec::new();
            while inner.order.len() > self.max {
                if let Some(old) = inner.order.pop_front() {
                    inner.map.remove(&old);
                    evicted.push(old);
                }
            }
            evicted
        };

        if !evicted.is_empty() {
            self.emit(Event::Deleted { ids: evicted });
        }
        self.emit(Event::Created { message: summary });
        id
    }

    pub fn list(&self, query: Option<&str>, offset: usize, limit: usize) -> Page {
        let inner = self.inner.read();
        let terms: Vec<String> = query
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();

        let mut total = 0;
        let mut unread = 0;
        let mut items = Vec::with_capacity(limit.min(inner.order.len()));
        for id in inner.order.iter().rev() {
            let Some(e) = inner.map.get(id) else { continue };
            if !terms.iter().all(|t| e.search.contains(t.as_str())) {
                continue;
            }
            if !e.summary.read {
                unread += 1;
            }
            if total >= offset && items.len() < limit {
                items.push(e.summary.clone());
            }
            total += 1;
        }
        Page { total, unread, items }
    }

    pub fn get(&self, id: &str) -> Option<(Summary, Bytes)> {
        let inner = self.inner.read();
        inner.map.get(id).map(|e| (e.summary.clone(), e.raw.clone()))
    }

    pub fn raw(&self, id: &str) -> Option<Bytes> {
        self.inner.read().map.get(id).map(|e| e.raw.clone())
    }

    pub fn set_read(&self, id: &str, read: bool) -> Option<Summary> {
        let summary = {
            let mut inner = self.inner.write();
            let e = inner.map.get_mut(id)?;
            if e.summary.read == read {
                return Some(e.summary.clone());
            }
            e.summary.read = read;
            e.summary.clone()
        };
        self.emit(Event::Updated { message: summary.clone() });
        Some(summary)
    }

    pub fn mark_all_read(&self) {
        let changed: Vec<Summary> = {
            let mut inner = self.inner.write();
            inner
                .map
                .values_mut()
                .filter(|e| !e.summary.read)
                .map(|e| {
                    e.summary.read = true;
                    e.summary.clone()
                })
                .collect()
        };
        for s in changed {
            self.emit(Event::Updated { message: s });
        }
    }

    pub fn delete(&self, id: &str) -> bool {
        let removed = {
            let mut inner = self.inner.write();
            if inner.map.remove(id).is_some() {
                inner.order.retain(|x| x != id);
                true
            } else {
                false
            }
        };
        if removed {
            self.emit(Event::Deleted { ids: vec![id.to_owned()] });
        }
        removed
    }

    pub fn clear(&self) {
        {
            let mut inner = self.inner.write();
            inner.order.clear();
            inner.map.clear();
        }
        self.emit(Event::Cleared);
    }

    pub fn count(&self) -> usize {
        self.inner.read().order.len()
    }

    pub fn max(&self) -> usize {
        self.max
    }
}
