//! Port of `FairCommandQueue`: priority jobs first, then viewers round-robin,
//! with a per-viewer cap, a total cap and a max age for waiting jobs.

use crate::logging::plog;
use parking_lot::{Condvar, Mutex};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

struct Job<T> {
    items: VecDeque<T>,
    user: String,
    t: Instant,
}

#[derive(Default, Clone, Debug)]
pub struct QueueStats {
    pub jobs: u64,
    pub stale: u64,
    pub capped: u64,
    pub overflow: u64,
}

struct Inner<T> {
    prio: VecDeque<Job<T>>,
    /// Insertion-ordered viewers (Python OrderedDict + move_to_end).
    order: VecDeque<String>,
    users: HashMap<String, VecDeque<Job<T>>>,
    cur: Option<Job<T>>,
    n: i64,
    stats: QueueStats,
    note_t: HashMap<&'static str, Instant>,
}

pub type CfgFn = Box<dyn Fn(&str, f64) -> f64 + Send + Sync>;

pub struct FairCommandQueue<T> {
    inner: Mutex<Inner<T>>,
    cv: Condvar,
    cfg: CfgFn,
}

impl<T> FairCommandQueue<T> {
    pub fn new(cfg: CfgFn) -> Self {
        Self {
            inner: Mutex::new(Inner {
                prio: VecDeque::new(),
                order: VecDeque::new(),
                users: HashMap::new(),
                cur: None,
                n: 0,
                stats: QueueStats::default(),
                note_t: HashMap::new(),
            }),
            cv: Condvar::new(),
            cfg,
        }
    }

    fn limit(&self, key: &str, default: f64, lo: f64, hi: f64) -> f64 {
        let v = (self.cfg)(key, default);
        let v = if v.is_nan() { default } else { v };
        v.min(hi).max(lo)
    }

    fn note(&self, g: &mut Inner<T>, kind: &'static str, user: &str) {
        let now = Instant::now();
        if g.note_t.get(kind).map(|t| now.duration_since(*t) < Duration::from_secs(10)).unwrap_or(false) {
            return;
        }
        g.note_t.insert(kind, now);
        match kind {
            "capped" => plog("QUEUE", format!("{user} has too many commands waiting - dropped their oldest so their newest runs (total dropped this way: {})", g.stats.capped)),
            "stale" => plog("QUEUE", format!("dropped a command from {user} that waited longer than {:.0}s (total: {})", self.limit("queue_max_age", 30.0, 3.0, 3600.0), g.stats.stale)),
            _ => plog("QUEUE", format!("queue full - dropped the oldest command from {user}, the viewer with the most waiting (total: {})", g.stats.overflow)),
        }
    }

    /// Priority item (console / staff / internal).
    pub fn put(&self, item: T, user: &str) {
        self.put_job(vec![item], user, true);
    }

    pub fn put_job(&self, items: Vec<T>, user: &str, prio: bool) {
        if items.is_empty() {
            return;
        }
        let count = items.len() as i64;
        let job = Job { items: items.into(), user: user.to_string(), t: Instant::now() };
        let mut g = self.inner.lock();
        if prio {
            g.prio.push_back(job);
        } else {
            let key = user.to_lowercase();
            if !g.users.contains_key(&key) {
                g.users.insert(key.clone(), VecDeque::new());
                g.order.push_back(key.clone());
            }
            let cap = self.limit("queue_per_user", 2.0, 1.0, 20.0) as usize;
            while g.users[&key].len() >= cap {
                let old = g.users.get_mut(&key).unwrap().pop_front().unwrap();
                g.n -= old.items.len() as i64;
                g.stats.capped += 1;
                self.note(&mut g, "capped", user);
            }
            g.users.get_mut(&key).unwrap().push_back(job);
            let maxjobs = self.limit("queue_max_jobs", 150.0, 10.0, 5000.0) as usize;
            while g.users.values().map(|d| d.len()).sum::<usize>() + 1 > maxjobs && !g.users.is_empty() {
                // the first viewer (in order) with the most waiting jobs, like Python's max()
                let mut big = g.order[0].clone();
                for k in g.order.iter() {
                    if g.users[k].len() > g.users[&big].len() {
                        big = k.clone();
                    }
                }
                let old = g.users.get_mut(&big).unwrap().pop_front().unwrap();
                g.n -= old.items.len() as i64;
                if g.users[&big].is_empty() {
                    g.users.remove(&big);
                    g.order.retain(|k| *k != big);
                }
                g.stats.overflow += 1;
                self.note(&mut g, "overflow", &old.user);
            }
        }
        g.n += count;
        g.stats.jobs += 1;
        self.cv.notify_one();
    }

    fn next_job(&self, g: &mut Inner<T>) -> Option<Job<T>> {
        if let Some(j) = g.prio.pop_front() {
            return Some(j);
        }
        let max_age = Duration::from_secs_f64(self.limit("queue_max_age", 30.0, 3.0, 3600.0));
        let now = Instant::now();
        while let Some(key) = g.order.front().cloned() {
            let dq = g.users.get_mut(&key).unwrap();
            let job = dq.pop_front();
            if dq.is_empty() {
                g.users.remove(&key);
                g.order.pop_front();
            } else {
                g.order.pop_front();
                g.order.push_back(key);
            }
            let Some(job) = job else { continue };
            if now.duration_since(job.t) > max_age {
                g.n -= job.items.len() as i64;
                g.stats.stale += 1;
                let u = job.user.clone();
                self.note(g, "stale", &u);
                continue;
            }
            return Some(job);
        }
        None
    }

    /// Next item; `None` on timeout (or immediately when `timeout` is zero and empty).
    pub fn get(&self, timeout: Option<Duration>) -> Option<T> {
        let end = timeout.map(|t| Instant::now() + t);
        let mut g = self.inner.lock();
        loop {
            if g.cur.as_ref().map(|c| c.items.is_empty()).unwrap_or(false) {
                g.cur = None;
            }
            if g.cur.is_none() {
                g.cur = self.next_job(&mut g);
            }
            if let Some(item) = g.cur.as_mut().and_then(|c| c.items.pop_front()) {
                g.n -= 1;
                return Some(item);
            }
            match end {
                None => self.cv.wait(&mut g),
                Some(e) => {
                    if Instant::now() >= e || self.cv.wait_until(&mut g, e).timed_out() {
                        // one more pass, then give up
                        if Instant::now() >= e {
                            return None;
                        }
                    }
                }
            }
        }
    }

    pub fn get_nowait(&self) -> Option<T> {
        self.get(Some(Duration::ZERO))
    }

    pub fn qsize(&self) -> usize {
        self.inner.lock().n.max(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.qsize() == 0
    }

    pub fn clear(&self) -> usize {
        let mut g = self.inner.lock();
        let n = g.n.max(0) as usize;
        g.prio.clear();
        g.users.clear();
        g.order.clear();
        g.cur = None;
        g.n = 0;
        n
    }

    pub fn waiting_viewers(&self) -> usize {
        self.inner.lock().users.len()
    }

    pub fn pending_for(&self, user: &str) -> usize {
        let key = user.to_lowercase();
        let g = self.inner.lock();
        let mut n = g.cur.as_ref().filter(|c| c.user.to_lowercase() == key).map(|c| c.items.len()).unwrap_or(0);
        n += g.users.get(&key).map(|d| d.iter().map(|j| j.items.len()).sum()).unwrap_or(0);
        n += g.prio.iter().filter(|j| j.user.to_lowercase() == key).map(|j| j.items.len()).sum::<usize>();
        n
    }

    pub fn stats(&self) -> QueueStats {
        self.inner.lock().stats.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q() -> FairCommandQueue<&'static str> {
        FairCommandQueue::new(Box::new(|_, d| d))
    }

    #[test]
    fn round_robin_and_priority() {
        let q = q();
        q.put_job(vec!["a1", "a2"], "alice", false);
        q.put_job(vec!["b1"], "bob", false);
        q.put("console", "[console]");
        assert_eq!(q.qsize(), 4);
        assert_eq!(q.get_nowait(), Some("console"));
        // a job's items run together, then the next viewer
        assert_eq!(q.get_nowait(), Some("a1"));
        assert_eq!(q.get_nowait(), Some("a2"));
        assert_eq!(q.get_nowait(), Some("b1"));
        assert_eq!(q.get_nowait(), None);
    }

    #[test]
    fn per_user_cap_drops_oldest() {
        let q = q();
        for x in ["1", "2", "3"] {
            q.put_job(vec![x], "spam", false);
        }
        assert_eq!(q.pending_for("SPAM"), 2);
        assert_eq!(q.get_nowait(), Some("2"));
        assert_eq!(q.stats().capped, 1);
    }
}
