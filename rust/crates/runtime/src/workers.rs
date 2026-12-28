//! Small, joinable queues. The writer pool has one thread, the provider
//! pool can make progress while an unrelated integration is slow.
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

type Work = Box<dyn FnOnce() + Send + 'static>;
pub struct Pool {
    tx: Option<mpsc::Sender<Work>>,
    threads: Vec<thread::JoinHandle<()>>,
}
impl Pool {
    pub fn new(name: &str, n: usize) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel::<Work>();
        let rx = Arc::new(Mutex::new(rx));
        let mut threads = Vec::with_capacity(n);
        for i in 0..n.max(1) {
            let rx = Arc::clone(&rx);
            threads.push(
                thread::Builder::new()
                    .name(format!("coderim-{name}-{i}"))
                    .spawn(move || {
                        loop {
                            let Ok(job) = rx.lock().expect("worker queue").recv() else {
                                break;
                            };
                            job()
                        }
                    })?,
            );
        }
        Ok(Self {
            tx: Some(tx),
            threads,
        })
    }
    pub fn submit(&self, job: impl FnOnce() + Send + 'static) -> bool {
        self.tx
            .as_ref()
            .is_some_and(|tx| tx.send(Box::new(job)).is_ok())
    }
    pub fn finish(&mut self) -> bool {
        self.tx.take();
        let mut success = true;
        for thread in self.threads.drain(..) {
            success &= thread.join().is_ok();
        }
        success
    }
}
impl Drop for Pool {
    fn drop(&mut self) {
        self.finish();
    }
}

pub struct Watches {
    _watcher: RecommendedWatcher,
    pending: Arc<AtomicBool>,
    pub attached: usize,
}
impl Watches {
    pub fn watch(roots: &[PathBuf], signal: impl Fn() + Send + 'static) -> notify::Result<Self> {
        Self::observe(roots, signal, relevant)
    }
    pub fn activity(roots: &[PathBuf], signal: impl Fn() + Send + 'static) -> notify::Result<Self> {
        Self::observe(roots, signal, |path| {
            relevant(path)
                || path.extension().is_some_and(|ext| ext == "json")
                    && path
                        .parent()
                        .and_then(Path::file_name)
                        .is_some_and(|name| name == "sessions" || name == "subagents")
                || path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|name| matches!(name, "opencode.db" | "opencode.db-wal"))
        })
    }
    fn observe(
        roots: &[PathBuf],
        signal: impl Fn() + Send + 'static,
        accepts: fn(&Path) -> bool,
    ) -> notify::Result<Self> {
        let pending = Arc::new(AtomicBool::new(false));
        let flag = pending.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
            if event.as_ref().is_ok_and(|ev| {
                matches!(ev.kind, EventKind::Access(_))
                    || !ev.paths.iter().any(|path| accepts(path))
            }) {
                return;
            }
            if !flag.swap(true, Ordering::AcqRel) {
                signal();
            }
        })?;
        let mut attached = 0;
        for root in roots {
            if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            // FSEvents matches the stream root literally, while notify
            // compares incoming paths to canonical roots. A user-chosen
            // parent may be reached through an alias (e.g. /var).
            #[cfg(target_os = "macos")]
            let Ok(root) = root.canonicalize() else {
                continue;
            };
            if watcher
                .watch(root.as_path(), RecursiveMode::Recursive)
                .is_ok()
            {
                attached += 1;
            }
        }
        Ok(Self {
            _watcher: watcher,
            pending,
            attached,
        })
    }
    pub fn take(&self) -> bool {
        self.pending.swap(false, Ordering::AcqRel)
    }
}
fn relevant(path: &Path) -> bool {
    path.extension().is_some_and(|s| s == "jsonl")
        || path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| matches!(s, "claude-limits.json" | "ClaudeLimits.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn writer_order_and_quit_are_deterministic() {
        let (tx, rx) = mpsc::channel();
        let mut pool = Pool::new("test", 1).unwrap();
        for i in 0..50 {
            let tx = tx.clone();
            assert!(pool.submit(move || tx.send(i).unwrap()));
        }
        assert!(pool.finish());
        assert!(!pool.submit(|| {}));
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            (0..50).collect::<Vec<_>>()
        );
    }
}
