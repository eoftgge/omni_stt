//! Downloads of large files: over several connections, since one is often much
//! slower than the line, and continued where they stopped.

#[cfg(test)]
mod tests;

use ring::digest::{Context, SHA256};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use ureq::Agent;
use ureq::tls::TlsConfig;

const CONNECTIONS: usize = 6;
const PART: u64 = 8 * 1024 * 1024;
/// Parts are written in order, so one slow part makes the rest wait in memory.
/// This is as many as may be held there.
const PARTS_AHEAD: u64 = 8;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);
/// For one part. A connection slower than 90 KB/s is worth opening again.
const PART_TIMEOUT: Duration = Duration::from_secs(90);

const ATTEMPTS: u32 = 6;
const MAX_BACKOFF: Duration = Duration::from_secs(10);
/// How often a waiting thread looks whether it has been cancelled.
const CANCEL_CHECK: Duration = Duration::from_millis(200);

pub struct Asset {
    pub url: &'static str,
    pub file_name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    pub fn done(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    fn take_back(&self, bytes: u64) {
        self.done.fetch_sub(bytes, Ordering::Relaxed);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    Cancelled,
    Failed(String),
}

impl Failure {
    pub fn io(what: &str, path: &Path) -> impl FnOnce(std::io::Error) -> Self {
        let place = format!("{what} {}", path.display());
        move |e| Self::Failed(format!("{place}: {e}"))
    }
}

/// Puts `asset` into `dir` and returns where it is. What has been downloaded
/// before a failure stays there as a `.part` file for the next attempt.
pub fn fetch(asset: &Asset, dir: &Path, progress: &Arc<Progress>) -> Result<PathBuf, Failure> {
    fs::create_dir_all(dir).map_err(Failure::io("Cannot create", dir))?;
    let target = dir.join(asset.file_name);
    if size_of(&target) == asset.size && sha256(&target, progress)? == asset.sha256 {
        progress.add(asset.size);
        return Ok(target);
    }

    let partial = dir.join(format!("{}.part", asset.file_name));
    download(asset, &partial, progress)?;
    if sha256(&partial, progress)? != asset.sha256 {
        let _ = fs::remove_file(&partial);
        progress.take_back(asset.size);
        return Err(Failure::Failed(format!(
            "{} arrived damaged, try again",
            asset.file_name
        )));
    }
    fs::rename(&partial, &target).map_err(Failure::io("Cannot save", &target))?;
    Ok(target)
}

fn size_of(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |meta| meta.len())
}

fn sha256(path: &Path, progress: &Progress) -> Result<String, Failure> {
    let mut file = File::open(path).map_err(Failure::io("Cannot read", path))?;
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        if progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        match file.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => context.update(&buffer[..n]),
            Err(e) => return Err(Failure::io("Cannot read", path)(e)),
        }
    }
    let digest = context.finish();
    Ok(digest.as_ref().iter().map(|b| format!("{b:02x}")).collect())
}

/// Parts travelling from the connections to the file.
#[derive(Default)]
struct Queue {
    next: u64,
    written: u64,
    ready: HashMap<u64, Vec<u8>>,
    failed: Option<String>,
    /// The writer is gone, nobody needs more parts.
    closed: bool,
}

struct Shared {
    url: &'static str,
    /// Where the first part starts: this much was there already.
    offset: u64,
    size: u64,
    agent: Agent,
    progress: Arc<Progress>,
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn parts(&self) -> u64 {
        (self.size - self.offset).div_ceil(PART)
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn wait<'a>(&self, queue: MutexGuard<'a, Queue>) -> MutexGuard<'a, Queue> {
        self.changed
            .wait_timeout(queue, CANCEL_CHECK)
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

/// Lets the connections go however the writer ends.
struct CloseOnDrop(Arc<Shared>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.queue().closed = true;
        self.0.changed.notify_all();
    }
}

fn download(asset: &Asset, partial: &Path, progress: &Arc<Progress>) -> Result<(), Failure> {
    if size_of(partial) > asset.size {
        fs::remove_file(partial).map_err(Failure::io("Cannot replace", partial))?;
    }
    let offset = size_of(partial);
    progress.add(offset);

    let shared = Arc::new(Shared {
        url: asset.url,
        offset,
        size: asset.size,
        agent: agent(),
        progress: Arc::clone(progress),
        queue: Mutex::default(),
        changed: Condvar::new(),
    });
    let parts = shared.parts();
    let _close = CloseOnDrop(Arc::clone(&shared));
    for _ in 0..CONNECTIONS.min(parts as usize) {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || run_connection(&shared));
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(partial)
        .map_err(Failure::io("Cannot write", partial))?;
    for index in 0..parts {
        let part = next_part(&shared, index)?;
        file.write_all(&part)
            .map_err(Failure::io("Cannot write", partial))?;
    }
    file.sync_all()
        .map_err(Failure::io("Cannot write", partial))
}

fn next_part(shared: &Shared, index: u64) -> Result<Vec<u8>, Failure> {
    let mut queue = shared.queue();
    loop {
        if shared.progress.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        if let Some(part) = queue.ready.remove(&index) {
            queue.written = index + 1;
            shared.changed.notify_all();
            return Ok(part);
        }
        if let Some(reason) = queue.failed.take() {
            return Err(Failure::Failed(reason));
        }
        queue = shared.wait(queue);
    }
}

fn run_connection(shared: &Shared) {
    loop {
        let mut queue = shared.queue();
        while !queue.closed && queue.next >= queue.written + PARTS_AHEAD {
            queue = shared.wait(queue);
        }
        if queue.closed || queue.next >= shared.parts() {
            return;
        }
        let index = queue.next;
        queue.next += 1;
        drop(queue);

        let part = fetch_part(shared, index);
        let mut queue = shared.queue();
        match part {
            Ok(Some(part)) => {
                queue.ready.insert(index, part);
            }
            Ok(None) => return,
            Err(reason) => queue.failed = Some(reason),
        }
        shared.changed.notify_all();
    }
}

/// `None` once nobody needs it any more.
fn fetch_part(shared: &Shared, index: u64) -> Result<Option<Vec<u8>>, String> {
    let start = shared.offset + index * PART;
    let end = (start + PART).min(shared.size);

    let mut attempt = 1;
    loop {
        let mut part = Vec::with_capacity((end - start) as usize);
        let result = read_range(shared, start, end, &mut part);
        if shared.queue().closed {
            return Ok(None);
        }
        let Err(reason) = result else {
            return Ok(Some(part));
        };
        shared.progress.take_back(part.len() as u64);
        tracing::warn!("Download attempt {attempt} of {ATTEMPTS} failed: {reason}");
        if attempt == ATTEMPTS {
            return Err(format!("Download failed: {reason}"));
        }

        let queue = shared.queue();
        let delay = Duration::from_secs(1 << (attempt - 1)).min(MAX_BACKOFF);
        let waited = shared
            .changed
            .wait_timeout_while(queue, delay, |queue| !queue.closed)
            .unwrap_or_else(PoisonError::into_inner);
        if waited.0.closed {
            return Ok(None);
        }
        attempt += 1;
    }
}

fn read_range(shared: &Shared, start: u64, end: u64, part: &mut Vec<u8>) -> Result<(), String> {
    let response = shared
        .agent
        .get(shared.url)
        .header("Range", format!("bytes={start}-{}", end - 1))
        .call()
        .map_err(|e| e.to_string())?;
    // Any other success is the whole file from its start.
    if response.status().as_u16() != 206 {
        return Err(format!("unexpected answer {}", response.status()));
    }

    let mut body = response.into_body().into_reader().take(end - start);
    let mut buffer = [0; 64 * 1024];
    loop {
        if shared.progress.is_cancelled() {
            return Err("cancelled".to_owned());
        }
        match body.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                part.extend_from_slice(&buffer[..n]);
                shared.progress.add(n as u64);
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    if part.len() as u64 == end - start {
        Ok(())
    } else {
        Err("the connection closed early".to_owned())
    }
}

fn agent() -> Agent {
    // Deprecated for its lack of post-quantum algorithms. The alternative needs
    // a C toolchain to build, and what is downloaded here is public anyway.
    #[expect(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder()
        .unversioned_rustls_crypto_provider(Arc::new(provider))
        .build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_recv_response(Some(RESPONSE_TIMEOUT))
        .timeout_recv_body(Some(PART_TIMEOUT))
        .build()
        .into()
}
