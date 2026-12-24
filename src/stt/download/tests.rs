use super::*;
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;

fn content(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + i / 7919) as u8).collect()
}

fn hash(data: &[u8]) -> &'static str {
    let digest = ring::digest::digest(&SHA256, data);
    let hex: String = digest.as_ref().iter().map(|b| format!("{b:02x}")).collect();
    hex.leak()
}

/// Serves ranges of `data`. The first `failures` requests break off halfway.
fn serve(data: Vec<u8>, failures: usize) -> (&'static str, Arc<Mutex<Vec<u64>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap()).leak();
    let starts = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&starts);
    let data = Arc::new(data);
    let left = Arc::new(AtomicUsize::new(failures));

    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (data, seen, left) = (Arc::clone(&data), Arc::clone(&seen), Arc::clone(&left));
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    if let Some(value) = line.to_lowercase().strip_prefix("range: bytes=") {
                        let (from, to) = value.trim().split_once('-').unwrap();
                        range = Some((from.parse().unwrap(), to.parse::<usize>().unwrap() + 1));
                    }
                    line.clear();
                }
                let (from, to): (usize, usize) = range.unwrap();
                seen.lock().unwrap().push(from as u64);
                let fails = left
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                    .is_ok();
                let sent = if fails { (from + to) / 2 } else { to };
                let mut stream = stream;
                let _ = write!(
                    stream,
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    to - from
                );
                let _ = stream.write_all(&data[from..sent]);
            });
        }
    });
    (url, starts)
}

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("omni_stt_dl_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn asset(url: &'static str, data: &[u8]) -> Asset {
    Asset {
        url,
        file_name: "model.bin",
        size: data.len() as u64,
        sha256: hash(data),
    }
}

#[test]
fn parts_come_together_in_order() {
    let dir = Dir::new("order");
    let data = content(PART as usize * 3 + 12_345);
    let (url, starts) = serve(data.clone(), 0);
    let progress = Arc::default();

    let path = fetch(&asset(url, &data), &dir.0, &progress).unwrap();

    assert!(fs::read(&path).unwrap() == data);
    assert_eq!(progress.done(), data.len() as u64);
    assert_eq!(starts.lock().unwrap().len(), 4);
    assert!(!dir.0.join("model.bin.part").exists());
}

#[test]
fn a_broken_connection_is_tried_again() {
    let dir = Dir::new("retry");
    let data = content(100_000);
    let (url, starts) = serve(data.clone(), 1);
    let progress = Arc::default();

    let path = fetch(&asset(url, &data), &dir.0, &progress).unwrap();

    assert!(fs::read(&path).unwrap() == data);
    assert_eq!(progress.done(), data.len() as u64);
    assert_eq!(starts.lock().unwrap().len(), 2);
}

#[test]
fn a_download_continues_where_it_stopped() {
    let dir = Dir::new("resume");
    let data = content(200_000);
    fs::write(dir.0.join("model.bin.part"), &data[..150_000]).unwrap();
    let (url, starts) = serve(data.clone(), 0);

    let path = fetch(&asset(url, &data), &dir.0, &Arc::default()).unwrap();

    assert!(fs::read(&path).unwrap() == data);
    assert_eq!(*starts.lock().unwrap(), [150_000]);
}

#[test]
fn a_finished_file_is_not_downloaded_again() {
    let dir = Dir::new("ready");
    let data = content(50_000);
    fs::write(dir.0.join("model.bin"), &data).unwrap();
    let progress = Arc::default();

    // nothing listens there
    let path = fetch(&asset("http://127.0.0.1:9/", &data), &dir.0, &progress);

    assert_eq!(path, Ok(dir.0.join("model.bin")));
    assert_eq!(progress.done(), data.len() as u64);
}

#[test]
fn a_damaged_file_is_thrown_away() {
    let dir = Dir::new("damaged");
    let data = content(50_000);
    let (url, _) = serve(content(50_001)[1..].to_vec(), 0);

    let result = fetch(&asset(url, &data), &dir.0, &Arc::default());

    assert!(matches!(result, Err(Failure::Failed(_))));
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
}

#[test]
fn cancelling_keeps_what_has_arrived() {
    let dir = Dir::new("cancel");
    let data = content(50_000);
    fs::write(dir.0.join("model.bin.part"), &data[..10_000]).unwrap();
    let progress = Arc::new(Progress::default());
    progress.cancel();
    let (url, _) = serve(data.clone(), 0);

    let result = fetch(&asset(url, &data), &dir.0, &progress);

    assert_eq!(result, Err(Failure::Cancelled));
    assert_eq!(size_of(&dir.0.join("model.bin.part")), 10_000);
}
