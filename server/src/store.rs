//! In-memory message store with a capacity limit, a live event feed and
//! optional on-disk persistence (one `.eml` + one `.json` sidecar per message).

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use bytes::Bytes;
use chrono::{DateTime, Utc};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc};
use tracing::{info, warn};

use crate::{
    mail::{self, Mailbox},
    metrics,
};

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub id: String,
    pub received_at: DateTime<Utc>,
    pub envelope_from: String,
    pub envelope_to: Vec<String>,
    pub helo: String,
    pub project: Option<String>,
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

/// What is persisted next to the raw message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub received_at: DateTime<Utc>,
    pub envelope_from: String,
    pub envelope_to: Vec<String>,
    #[serde(default)]
    pub helo: String,
    #[serde(default)]
    pub read: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Envelope {
    pub from: String,
    pub to: Vec<String>,
    pub helo: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Created { message: Summary },
    Deleted { ids: Vec<String> },
    Updated { message: Summary },
    Cleared,
}

/// Filters shared by listing, waiting and the MailHog search API.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct Filter {
    /// Free text: every whitespace-separated term must match.
    pub q: Option<String>,
    /// Recipient (envelope or To/Cc). Exact when it contains `@`, substring otherwise.
    pub to: Option<String>,
    /// Sender (envelope or From), substring.
    pub from: Option<String>,
    /// Subject, substring.
    pub subject: Option<String>,
    /// `X-Bailee-Project` header value, exact.
    pub project: Option<String>,
    /// Only messages received at or after this time (RFC 3339 or epoch millis).
    pub since: Option<String>,
    /// Only messages received after the message with this id.
    pub after: Option<String>,
    /// Case-insensitive substring of the raw message source.
    pub contains: Option<String>,
}

struct Compiled {
    terms: Vec<String>,
    to: Option<String>,
    from: Option<String>,
    subject: Option<String>,
    project: Option<String>,
    since: Option<DateTime<Utc>>,
    after: Option<String>,
    contains: Option<Vec<u8>>,
}

fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty()
        || hay
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

fn lower(s: &Option<String>) -> Option<String> {
    s.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if let Ok(ms) = s.parse::<i64>() {
        return DateTime::from_timestamp_millis(ms);
    }
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

impl Filter {
    fn compile(&self) -> Compiled {
        Compiled {
            terms: self
                .q
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .map(str::to_lowercase)
                .collect(),
            to: lower(&self.to),
            from: lower(&self.from),
            subject: lower(&self.subject),
            project: self.project.clone().filter(|p| !p.is_empty()),
            since: self.since.as_deref().and_then(parse_time),
            after: self.after.clone().filter(|a| !a.is_empty()),
            contains: lower(&self.contains).map(String::into_bytes),
        }
    }
}

impl Compiled {
    fn matches(&self, e: &Entry) -> bool {
        let s = &e.summary;
        if let Some(after) = &self.after
            && s.id.as_str() <= after.as_str()
        {
            return false;
        }
        if let Some(since) = self.since
            && s.received_at < since
        {
            return false;
        }
        if let Some(p) = &self.project
            && s.project.as_ref() != Some(p)
        {
            return false;
        }
        if let Some(subj) = &self.subject
            && !s
                .subject
                .as_deref()
                .unwrap_or_default()
                .to_lowercase()
                .contains(subj.as_str())
        {
            return false;
        }
        if let Some(to) = &self.to {
            let exact = to.contains('@');
            let hit = |a: &str| {
                let a = a.to_lowercase();
                if exact {
                    a == *to
                } else {
                    a.contains(to.as_str())
                }
            };
            let any = s.envelope_to.iter().any(|a| hit(a))
                || s.to
                    .iter()
                    .chain(&s.cc)
                    .filter_map(|m| m.address.as_deref())
                    .any(hit);
            if !any {
                return false;
            }
        }
        if let Some(from) = &self.from {
            let any = s.envelope_from.to_lowercase().contains(from.as_str())
                || s.from.iter().any(|m| {
                    m.address
                        .as_deref()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(from.as_str())
                        || m.name
                            .as_deref()
                            .unwrap_or_default()
                            .to_lowercase()
                            .contains(from.as_str())
                });
            if !any {
                return false;
            }
        }
        if let Some(c) = &self.contains
            && !contains_ci(&e.raw, c)
        {
            return false;
        }
        self.terms.iter().all(|t| e.search.contains(t.as_str()))
    }
}

struct Entry {
    summary: Summary,
    raw: Bytes,
    search: String,
}

#[derive(Default)]
struct Inner {
    /// Keyed by id. Ids are UUIDv7, which sort by creation time, so iteration
    /// order is oldest first and listing needs no hashing or separate index.
    entries: BTreeMap<String, Entry>,
}

enum PersistOp {
    Save(Meta, Bytes),
    Meta(Meta),
    Delete(Vec<String>),
    Clear,
}

pub struct Store {
    inner: RwLock<Inner>,
    max: usize,
    max_age: Option<std::time::Duration>,
    events: broadcast::Sender<Event>,
    persist: Option<mpsc::UnboundedSender<PersistOp>>,
}

pub struct Page {
    pub total: usize,
    pub unread: usize,
    pub items: Vec<Summary>,
}

#[derive(Debug, Serialize)]
pub struct MailboxCount {
    pub name: String,
    pub total: usize,
    pub unread: usize,
}

#[derive(Debug, Serialize)]
pub struct Mailboxes {
    pub recipients: Vec<MailboxCount>,
    pub projects: Vec<MailboxCount>,
}

fn build_entry(meta: Meta, raw: Bytes) -> Entry {
    let ov = mail::overview(&raw);
    let mut search = ov.search_text();
    search.push(' ');
    search.push_str(&meta.envelope_from.to_lowercase());
    for r in &meta.envelope_to {
        search.push(' ');
        search.push_str(&r.to_lowercase());
    }
    if let Some(p) = &ov.project {
        search.push(' ');
        search.push_str(&p.to_lowercase());
    }
    Entry {
        summary: Summary {
            id: meta.id,
            received_at: meta.received_at,
            envelope_from: meta.envelope_from,
            envelope_to: meta.envelope_to,
            helo: meta.helo,
            project: ov.project,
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
            read: meta.read,
        },
        raw,
        search,
    }
}

fn meta_of(s: &Summary) -> Meta {
    Meta {
        id: s.id.clone(),
        received_at: s.received_at,
        envelope_from: s.envelope_from.clone(),
        envelope_to: s.envelope_to.clone(),
        helo: s.helo.clone(),
        read: s.read,
    }
}

impl Store {
    /// Create a store. With `dir`, previously saved messages are loaded and
    /// every change is written back by a background task.
    pub fn new(max: usize, dir: Option<PathBuf>) -> std::io::Result<Self> {
        let (events, _) = broadcast::channel(4096);
        let mut store = Self {
            inner: RwLock::new(Inner::default()),
            max: max.max(1),
            max_age: None,
            events,
            persist: None,
        };
        if let Some(dir) = dir {
            std::fs::create_dir_all(&dir)?;
            store.load(&dir);
            let (tx, rx) = mpsc::unbounded_channel();
            std::thread::Builder::new()
                .name("bailee-persist".into())
                .spawn(move || persist_loop(dir, rx))?;
            store.persist = Some(tx);
            // Apply the capacity limit to what was loaded (removes files too).
            let evicted = store.evict();
            if !evicted.is_empty() {
                store.persist(PersistOp::Delete(evicted));
            }
        }
        metrics::STORED.set(store.count() as u64);
        Ok(store)
    }

    fn load(&mut self, dir: &std::path::Path) {
        let mut metas: BTreeMap<String, Meta> = BTreeMap::new();
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().is_some_and(|e| e == "json") {
                match std::fs::read(&p).map(|b| serde_json::from_slice::<Meta>(&b)) {
                    Ok(Ok(m)) => {
                        metas.insert(m.id.clone(), m);
                    }
                    _ => warn!("skipping unreadable {}", p.display()),
                }
            }
        }
        let inner = self.inner.get_mut();
        for (id, meta) in metas {
            match std::fs::read(dir.join(format!("{id}.eml"))) {
                Ok(raw) => {
                    inner
                        .entries
                        .insert(id, build_entry(meta, Bytes::from(raw)));
                }
                Err(e) => warn!("missing .eml for {id}: {e}"),
            }
        }
        info!(
            "loaded {} messages from {}",
            inner.entries.len(),
            dir.display()
        );
    }

    fn persist(&self, op: PersistOp) {
        if let Some(tx) = &self.persist {
            let _ = tx.send(op);
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }

    fn evict(&self) -> Vec<String> {
        let mut inner = self.inner.write();
        let mut evicted = Vec::new();
        while inner.entries.len() > self.max {
            if let Some((old, _)) = inner.entries.pop_first() {
                evicted.push(old);
            }
        }
        evicted
    }

    pub fn insert(&self, env: Envelope, raw: Bytes) -> String {
        let id = uuid::Uuid::now_v7().simple().to_string();
        let meta = Meta {
            id: id.clone(),
            received_at: Utc::now(),
            envelope_from: env.from,
            envelope_to: env.to,
            helo: env.helo,
            read: false,
        };
        let entry = build_entry(meta.clone(), raw.clone());
        let summary = entry.summary.clone();

        {
            let mut inner = self.inner.write();
            inner.entries.insert(id.clone(), entry);
        }
        self.persist(PersistOp::Save(meta, raw));
        let evicted = self.evict();
        if !evicted.is_empty() {
            self.persist(PersistOp::Delete(evicted.clone()));
            self.emit(Event::Deleted { ids: evicted });
        }
        metrics::STORED.set(self.count() as u64);
        self.emit(Event::Created { message: summary });
        id
    }

    /// Newest first.
    pub fn list(&self, filter: &Filter, offset: usize, limit: usize) -> Page {
        let f = filter.compile();
        let inner = self.inner.read();
        let mut total = 0;
        let mut unread = 0;
        let mut items = Vec::with_capacity(limit.min(inner.entries.len()));
        for e in inner.entries.values().rev() {
            if !f.matches(e) {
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
        Page {
            total,
            unread,
            items,
        }
    }

    /// Newest matching message, with its raw source.
    pub fn latest(&self, filter: &Filter) -> Option<(Summary, Bytes)> {
        let f = filter.compile();
        let inner = self.inner.read();
        inner
            .entries
            .values()
            .rev()
            .find(|e| f.matches(e))
            .map(|e| (e.summary.clone(), e.raw.clone()))
    }

    /// Newest message matching `filter`, waiting up to `wait` for one to arrive.
    pub async fn wait_latest(
        &self,
        filter: &Filter,
        wait: std::time::Duration,
    ) -> Option<(Summary, Bytes)> {
        // Subscribe before the first lookup so nothing slips through in between.
        let mut rx = self.subscribe();
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if let Some(hit) = self.latest(filter) {
                return Some(hit);
            }
            loop {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Ok(Event::Created { .. }))
                    | Ok(Err(broadcast::error::RecvError::Lagged(_))) => break,
                    Ok(Ok(_)) => continue,
                    Ok(Err(broadcast::error::RecvError::Closed)) | Err(_) => return None,
                }
            }
        }
    }

    /// Messages in storage order (oldest first) with raw data, for the MailHog API.
    pub fn slice_with_raw(
        &self,
        filter: &Filter,
        offset: usize,
        limit: usize,
        newest_first: bool,
    ) -> (usize, Vec<(Summary, Bytes)>) {
        let f = filter.compile();
        let inner = self.inner.read();
        let iter: Box<dyn Iterator<Item = &Entry>> = if newest_first {
            Box::new(inner.entries.values().rev())
        } else {
            Box::new(inner.entries.values())
        };
        let mut total = 0;
        let mut out = Vec::new();
        for e in iter {
            if !f.matches(e) {
                continue;
            }
            if total >= offset && out.len() < limit {
                out.push((e.summary.clone(), e.raw.clone()));
            }
            total += 1;
        }
        (total, out)
    }

    pub fn mailboxes(&self) -> Mailboxes {
        let inner = self.inner.read();
        let mut rcpt: HashMap<String, MailboxCount> = HashMap::new();
        let mut proj: HashMap<String, MailboxCount> = HashMap::new();
        for e in inner.entries.values() {
            let s = &e.summary;
            let mut seen: Vec<String> = s.envelope_to.iter().map(|a| a.to_lowercase()).collect();
            seen.sort();
            seen.dedup();
            for a in seen {
                let c = rcpt.entry(a.clone()).or_insert(MailboxCount {
                    name: a,
                    total: 0,
                    unread: 0,
                });
                c.total += 1;
                c.unread += usize::from(!s.read);
            }
            if let Some(p) = &s.project {
                let c = proj.entry(p.clone()).or_insert(MailboxCount {
                    name: p.clone(),
                    total: 0,
                    unread: 0,
                });
                c.total += 1;
                c.unread += usize::from(!s.read);
            }
        }
        let sort = |m: HashMap<String, MailboxCount>| {
            let mut v: Vec<_> = m.into_values().collect();
            v.sort_by(|a, b| b.total.cmp(&a.total).then_with(|| a.name.cmp(&b.name)));
            v
        };
        Mailboxes {
            recipients: sort(rcpt),
            projects: sort(proj),
        }
    }

    pub fn get(&self, id: &str) -> Option<(Summary, Bytes)> {
        let inner = self.inner.read();
        inner
            .entries
            .get(id)
            .map(|e| (e.summary.clone(), e.raw.clone()))
    }

    pub fn raw(&self, id: &str) -> Option<Bytes> {
        self.inner.read().entries.get(id).map(|e| e.raw.clone())
    }

    pub fn set_read(&self, id: &str, read: bool) -> Option<Summary> {
        let changed = self.set_read_many(&[id.to_owned()], read);
        changed
            .into_iter()
            .next()
            .or_else(|| self.get(id).map(|(s, _)| s))
    }

    /// Returns the summaries that actually changed.
    pub fn set_read_many(&self, ids: &[String], read: bool) -> Vec<Summary> {
        let changed: Vec<Summary> = {
            let mut inner = self.inner.write();
            ids.iter()
                .filter_map(|id| {
                    let e = inner.entries.get_mut(id)?;
                    if e.summary.read == read {
                        return None;
                    }
                    e.summary.read = read;
                    Some(e.summary.clone())
                })
                .collect()
        };
        for s in &changed {
            self.persist(PersistOp::Meta(meta_of(s)));
            self.emit(Event::Updated { message: s.clone() });
        }
        changed
    }

    pub fn mark_all_read(&self) {
        let ids: Vec<String> = self.inner.read().entries.keys().cloned().collect();
        self.set_read_many(&ids, true);
    }

    pub fn delete(&self, id: &str) -> bool {
        !self.delete_many(&[id.to_owned()]).is_empty()
    }

    pub fn delete_many(&self, ids: &[String]) -> Vec<String> {
        let removed: Vec<String> = {
            let mut inner = self.inner.write();
            ids.iter()
                .filter(|id| inner.entries.remove(*id).is_some())
                .cloned()
                .collect()
        };
        if !removed.is_empty() {
            self.persist(PersistOp::Delete(removed.clone()));
            metrics::STORED.set(self.count() as u64);
            self.emit(Event::Deleted {
                ids: removed.clone(),
            });
        }
        removed
    }

    pub fn clear(&self) {
        {
            let mut inner = self.inner.write();
            inner.entries.clear();
        }
        self.persist(PersistOp::Clear);
        metrics::STORED.set(0);
        self.emit(Event::Cleared);
    }

    /// Delete messages older than `max_age` as well (see [`Store::expire`]).
    pub fn with_max_age(mut self, max_age: Option<std::time::Duration>) -> Self {
        self.max_age = max_age;
        self
    }

    pub fn max_age(&self) -> Option<std::time::Duration> {
        self.max_age
    }

    /// Delete every message received more than `max_age` ago; returns how many.
    pub fn expire(&self) -> usize {
        let Some(age) = self.max_age else { return 0 };
        let Ok(age) = chrono::Duration::from_std(age) else {
            return 0;
        };
        let cutoff = Utc::now() - age;
        let old: Vec<String> = {
            let inner = self.inner.read();
            inner
                .entries
                .iter()
                .take_while(|(_, e)| e.summary.received_at < cutoff)
                .map(|(id, _)| id.clone())
                .collect()
        };
        if old.is_empty() {
            return 0;
        }
        self.delete_many(&old).len()
    }

    pub fn count(&self) -> usize {
        self.inner.read().entries.len()
    }

    pub fn max(&self) -> usize {
        self.max
    }

    pub fn persistent(&self) -> bool {
        self.persist.is_some()
    }
}

fn persist_loop(dir: PathBuf, mut rx: mpsc::UnboundedReceiver<PersistOp>) {
    let write_meta = |m: &Meta| {
        let tmp = dir.join(format!("{}.json.tmp", m.id));
        let res = serde_json::to_vec(m)
            .map_err(std::io::Error::other)
            .and_then(|b| std::fs::write(&tmp, b))
            .and_then(|_| std::fs::rename(&tmp, dir.join(format!("{}.json", m.id))));
        if let Err(e) = res {
            warn!("persist meta {}: {e}", m.id);
        }
    };
    while let Some(op) = rx.blocking_recv() {
        match op {
            PersistOp::Save(meta, raw) => {
                // Write the .eml first; the .json marks the message as complete.
                if let Err(e) = std::fs::write(dir.join(format!("{}.eml", meta.id)), &raw) {
                    warn!("persist {}: {e}", meta.id);
                    continue;
                }
                write_meta(&meta);
            }
            PersistOp::Meta(meta) => write_meta(&meta),
            PersistOp::Delete(ids) => {
                for id in ids {
                    let _ = std::fs::remove_file(dir.join(format!("{id}.json")));
                    let _ = std::fs::remove_file(dir.join(format!("{id}.eml")));
                }
            }
            PersistOp::Clear => {
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.extension()
                            .is_some_and(|x| x == "eml" || x == "json" || x == "tmp")
                        {
                            let _ = std::fs::remove_file(p);
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env() -> Envelope {
        Envelope {
            from: "a@x.test".into(),
            to: vec!["b@x.test".into()],
            helo: "t".into(),
        }
    }

    #[test]
    fn newest_first_and_eviction_keep_arrival_order() {
        let store = Store::new(100, None).unwrap();
        let ids: Vec<String> = (0..300)
            .map(|i| store.insert(env(), Bytes::from(format!("Subject: {i}\r\n\r\nx"))))
            .collect();
        // Ids created in a burst (same millisecond) must still sort in order.
        assert!(ids.windows(2).all(|w| w[0] < w[1]));
        let page = store.list(&Filter::default(), 0, 3);
        assert_eq!(page.total, 100);
        let subjects: Vec<_> = page
            .items
            .iter()
            .map(|s| s.subject.clone().unwrap())
            .collect();
        assert_eq!(subjects, ["299", "298", "297"]);
        // The oldest 200 were evicted.
        assert!(store.get(&ids[199]).is_none());
        assert!(store.get(&ids[200]).is_some());
    }

    #[test]
    fn expire_removes_only_old_messages() {
        let store = Store::new(10, None)
            .unwrap()
            .with_max_age(Some(std::time::Duration::from_secs(3600)));
        let old = store.insert(env(), Bytes::from_static(b"Subject: old\r\n\r\nx"));
        store.insert(env(), Bytes::from_static(b"Subject: new\r\n\r\nx"));
        store
            .inner
            .write()
            .entries
            .get_mut(&old)
            .unwrap()
            .summary
            .received_at -= chrono::Duration::hours(2);
        assert_eq!(store.expire(), 1);
        assert_eq!(store.count(), 1);
        assert!(store.get(&old).is_none());
    }
}
