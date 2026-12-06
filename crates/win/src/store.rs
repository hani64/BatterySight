use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use batterysight_core::history::{self, Sample};
use batterysight_core::settings::Settings;

use crate::trace;

const SETTINGS: &str = "settings.toml";

const SETTINGS_BAD: &str = "settings.toml.bad";

const SETTINGS_TMP: &str = "settings.toml.tmp";
const HISTORY: &str = "history.tsv";

const HISTORY_BAD: &str = "history.tsv.bad";

const HISTORY_TMP: &str = "history.tsv.tmp";

const STOP_WAIT: Duration = Duration::from_secs(1);

const READ_RETRIES: u32 = 4;
const READ_RETRY_GAP: Duration = Duration::from_millis(100);

enum Job {
    Save(Settings),
    Append(String),
    Run(Box<dyn FnOnce() + Send>),
}

pub struct Store {
    root: Option<PathBuf>,
    jobs: Sender<Job>,

    done: Receiver<()>,

    writer: Option<JoinHandle<()>>,

    keep_existing: Arc<AtomicBool>,

    history_unread: AtomicBool,
}

impl Store {
    pub fn start() -> Store {
        let root = env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("BatterySight"));
        Store::start_in(root)
    }

    fn start_in(root: Option<PathBuf>) -> Store {
        let (jobs, queue) = mpsc::channel();
        let (done_tx, done) = mpsc::channel::<()>();
        let keep_existing = Arc::new(AtomicBool::new(false));
        let writer_root = root.clone();
        let writer_keep = Arc::clone(&keep_existing);
        let writer = thread::Builder::new()
            .name("batterysight-store".into())
            .spawn(move || {
                write_loop(writer_root.as_deref(), &writer_keep, &queue);
                drop(done_tx);
            })
            .ok();
        Store {
            root,
            jobs,
            done,
            writer,
            keep_existing,
            history_unread: AtomicBool::new(false),
        }
    }

    pub fn load_settings(&self) -> Settings {
        let Some(root) = &self.root else {
            return Settings::default();
        };
        let path = root.join(SETTINGS);
        let bytes = match read_retrying(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Settings::default(),
            Err(e) => {
                trace::store_line(&format!("settings unreadable: {e}"));
                self.keep_existing.store(true, Ordering::Relaxed);
                return Settings::default();
            }
        };
        let reason = match std::str::from_utf8(&bytes) {
            Ok(text) => match Settings::from_toml(text.trim_start_matches('\u{FEFF}')) {
                Ok(settings) => return settings,
                Err(e) => e.to_string(),
            },
            Err(_) => "invalid settings: not UTF-8".to_owned(),
        };
        trace::store_line(&format!("settings rejected: {reason}"));
        if let Err(e) = fs::rename(&path, root.join(SETTINGS_BAD)) {
            trace::store_line(&format!("settings not set aside: {e}"));
            self.keep_existing.store(true, Ordering::Relaxed);
        }
        Settings::default()
    }

    pub fn settings_loaded(&self) -> bool {
        !self.keep_existing.load(Ordering::Relaxed)
    }

    pub fn save_settings(&self, settings: Settings) {
        let _ = self.jobs.send(Job::Save(settings));
    }

    pub fn append_history(&self, line: String) {
        let _ = self.jobs.send(Job::Append(line));
    }

    pub fn history_loaded(&self) -> bool {
        !self.history_unread.load(Ordering::Relaxed)
    }

    pub fn load_history(&self, now_unix_ms: u64) -> Vec<Sample> {
        let Some(root) = &self.root else {
            return Vec::new();
        };
        let bytes = match read_retrying(&root.join(HISTORY)) {
            Ok(bytes) => bytes,
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    trace::store_line(&format!("history unreadable: {e}"));
                    self.history_unread.store(true, Ordering::Relaxed);
                }
                return Vec::new();
            }
        };
        let parsed = history::read(&String::from_utf8_lossy(&bytes), now_unix_ms);
        if parsed.dirty {
            let root = root.clone();
            self.run(Box::new(move || prune_history(&root, now_unix_ms)));
        }
        parsed.samples
    }

    pub fn run(&self, job: Box<dyn FnOnce() + Send>) {
        let _ = self.jobs.send(Job::Run(job));
    }

    pub fn stop(self) {
        let Store {
            jobs, done, writer, ..
        } = self;
        drop(jobs);

        if done.recv_timeout(STOP_WAIT) == Err(mpsc::RecvTimeoutError::Disconnected)
            && let Some(writer) = writer
        {
            let _ = writer.join();
        }
    }
}

fn read_retrying(path: &Path) -> io::Result<Vec<u8>> {
    let mut retries = 0;
    loop {
        match fs::read(path) {
            Err(e) if e.kind() != ErrorKind::NotFound && retries < READ_RETRIES => {
                retries += 1;
                thread::sleep(READ_RETRY_GAP);
            }
            result => return result,
        }
    }
}

#[derive(Default)]
struct Pending {
    settings: Option<Settings>,
    lines: String,
}

fn write_loop(root: Option<&Path>, keep_existing: &AtomicBool, queue: &Receiver<Job>) {
    let mut pending = Pending::default();
    while let Ok(first) = queue.recv() {
        for job in std::iter::once(first).chain(queue.try_iter()) {
            match job {
                Job::Save(settings) => pending.settings = Some(settings),
                Job::Append(line) => {
                    pending.lines.push_str(&line);
                    pending.lines.push('\n');
                }
                Job::Run(job) => {
                    flush(root, keep_existing, &mut pending);
                    if panic::catch_unwind(AssertUnwindSafe(job)).is_err() {
                        trace::store_line("job panicked");
                    }
                }
            }
        }
        flush(root, keep_existing, &mut pending);
    }
}

fn flush(root: Option<&Path>, keep_existing: &AtomicBool, pending: &mut Pending) {
    let Pending { settings, lines } = std::mem::take(pending);
    let Some(root) = root else {
        return;
    };
    if let Some(settings) = settings
        && let Err(e) = save(root, &settings, keep_existing)
    {
        trace::store_line(&format!("save failed: {e}"));
    }
    if !lines.is_empty()
        && let Err(e) = append(root, &lines)
    {
        trace::store_line(&format!("append failed: {e}"));
    }
}

fn save(root: &Path, settings: &Settings, keep_existing: &AtomicBool) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let path = root.join(SETTINGS);
    if keep_existing.load(Ordering::Relaxed) {
        match fs::rename(&path, root.join(SETTINGS_BAD)) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
            _ => keep_existing.store(false, Ordering::Relaxed),
        }
    }
    replace(
        &path,
        &root.join(SETTINGS_TMP),
        settings.to_toml().as_bytes(),
    )
}

fn replace(path: &Path, tmp: &Path, bytes: &[u8]) -> io::Result<()> {
    let result = write_synced(tmp, bytes).and_then(|()| fs::rename(tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn append(root: &Path, text: &str) -> io::Result<()> {
    fs::create_dir_all(root)?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(root.join(HISTORY))?
        .write_all(text.as_bytes())
}

fn prune_history(root: &Path, now_unix_ms: u64) {
    let path = root.join(HISTORY);
    let result = fs::read(&path).and_then(|bytes| {
        let parsed = history::read(&String::from_utf8_lossy(&bytes), now_unix_ms);
        if !parsed.dirty {
            return Ok(());
        }
        if parsed.suspect {
            write_synced(&root.join(HISTORY_BAD), &bytes)?;
            trace::store_line("history set aside as history.tsv.bad");
        }
        let text: String = parsed.samples.iter().map(|s| s.to_line() + "\n").collect();
        replace(&path, &root.join(HISTORY_TMP), text.as_bytes())
    });
    if let Err(e) = result {
        trace::store_line(&format!("history not pruned: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use batterysight_core::history::{KEEP_MS, Sample};
    use batterysight_core::model::{Charge, DeviceKey, Level, Presence, Source};
    use batterysight_core::settings::{DisplayMode, Threshold};
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> TempDir {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "batterysight-store-test-{}-{nanos}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn open(dir: &TempDir) -> Store {
        Store::start_in(Some(dir.path().to_path_buf()))
    }

    #[test]
    fn missing_settings_are_defaults() {
        let dir = TempDir::new();
        let store = open(&dir);
        assert_eq!(store.load_settings(), Settings::default());
        assert!(store.settings_loaded());
        store.stop();
        assert!(!dir.path().join("settings.toml.bad").exists());
    }

    #[test]
    fn corrupt_settings_fall_back_to_defaults() {
        let dir = TempDir::new();
        let file = dir.path().join("settings.toml");
        for garbage in [
            &b"order = [\x00 garbage"[..],
            b"[thresholds]\na = 0\n",
            b"\xFF\xFE",
        ] {
            fs::write(&file, garbage).unwrap();
            let store = open(&dir);

            assert_eq!(store.load_settings(), Settings::default());

            assert!(store.settings_loaded());
            store.stop();
            assert!(!file.exists());
            assert_eq!(
                fs::read(dir.path().join("settings.toml.bad")).unwrap(),
                garbage
            );
        }
    }

    #[test]
    fn save_is_atomic() {
        let dir = TempDir::new();
        let mut settings = Settings {
            display: DisplayMode::Tray,
            ..Settings::default()
        };
        let store = open(&dir);
        store.save_settings(settings.clone());
        store.stop();
        assert!(dir.path().join("settings.toml").exists());

        let store = open(&dir);
        settings.set_threshold(&DeviceKey("logi:0ABA:255".into()), Threshold::Off);
        store.save_settings(settings.clone());
        store.stop();

        let text = fs::read_to_string(dir.path().join("settings.toml")).unwrap();
        assert_eq!(Settings::from_toml(&text), Ok(settings.clone()));
        assert!(!dir.path().join("settings.toml.tmp").exists());
        assert!(!dir.path().join("settings.toml.bad").exists());

        let store = open(&dir);
        assert_eq!(store.load_settings(), settings);
        store.stop();
    }

    fn hold(path: &Path, share: u32) -> fs::File {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(share)
            .open(path)
            .unwrap()
    }

    #[test]
    fn unreadable_settings_are_kept_as_bad_on_save() {
        let dir = TempDir::new();
        let file = dir.path().join("settings.toml");
        let original = b"autostart = true\n";
        fs::write(&file, original).unwrap();
        let store = open(&dir);

        let held = hold(&file, 0);
        assert_eq!(store.load_settings(), Settings::default());

        assert!(!store.settings_loaded());
        drop(held);
        let saved = Settings {
            display: DisplayMode::Tray,
            ..Settings::default()
        };
        store.save_settings(saved.clone());
        store.stop();

        assert_eq!(
            fs::read(dir.path().join("settings.toml.bad")).unwrap(),
            original
        );
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(Settings::from_toml(&text), Ok(saved));
    }

    #[test]
    fn corrupt_settings_that_cannot_be_renamed_are_kept_as_bad_on_save() {
        let dir = TempDir::new();
        let file = dir.path().join("settings.toml");
        let garbage = b"order = [";
        fs::write(&file, garbage).unwrap();
        let store = open(&dir);

        let held = hold(&file, FILE_SHARE_READ.0);
        assert_eq!(store.load_settings(), Settings::default());
        assert!(!store.settings_loaded());
        drop(held);
        assert_eq!(fs::read(&file).unwrap(), garbage);
        store.save_settings(Settings::default());
        store.stop();

        assert_eq!(
            fs::read(dir.path().join("settings.toml.bad")).unwrap(),
            garbage
        );
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(Settings::from_toml(&text), Ok(Settings::default()));
    }

    #[test]
    fn writes_queued_before_a_job_are_done_before_it_runs() {
        let dir = TempDir::new();
        let store = open(&dir);

        let (release, wait) = mpsc::channel::<()>();
        store.run(Box::new(move || {
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }));
        store.save_settings(Settings::default());
        store.append_history("1".into());
        let (seen_tx, seen) = mpsc::channel();
        let root = dir.path().to_path_buf();
        store.run(Box::new(move || {
            let _ = seen_tx.send((
                root.join("settings.toml").exists(),
                fs::read_to_string(root.join("history.tsv")).unwrap_or_default(),
            ));
        }));
        drop(release);
        store.stop();

        assert_eq!(seen.try_recv(), Ok((true, "1\n".to_owned())));
    }

    #[test]
    fn a_panicking_job_does_not_stop_the_writer() {
        let dir = TempDir::new();
        let store = open(&dir);
        store.append_history("1".into());
        store.run(Box::new(|| panic!("job failed")));
        store.append_history("2".into());
        store.stop();

        assert_eq!(
            fs::read_to_string(dir.path().join("history.tsv")).unwrap(),
            "1\n2\n"
        );
    }

    #[test]
    fn append_history_appends_lines() {
        let dir = TempDir::new();
        let store = open(&dir);
        store.append_history("1\tlogi:0ABA:255\t80".into());
        store.append_history("2\tlogi:0ABA:255\t79".into());
        store.stop();
        let store = open(&dir);
        store.append_history("3\tlogi:0ABA:255\t78".into());
        store.stop();

        assert_eq!(
            fs::read_to_string(dir.path().join("history.tsv")).unwrap(),
            "1\tlogi:0ABA:255\t80\n2\tlogi:0ABA:255\t79\n3\tlogi:0ABA:255\t78\n"
        );
    }

    #[test]
    fn creates_the_root_on_first_write() {
        let dir = TempDir::new();
        let root = dir.path().join("BatterySight");
        let store = Store::start_in(Some(root.clone()));
        store.save_settings(Settings::default());
        store.stop();
        assert!(root.join("settings.toml").exists());
    }

    #[test]
    fn jobs_run_on_the_writer_thread_in_order() {
        let dir = TempDir::new();
        let store = open(&dir);
        let caller = std::thread::current().id();
        let (tx, rx) = mpsc::channel();
        for i in 0..3 {
            let tx = tx.clone();
            store.run(Box::new(move || {
                tx.send((i, std::thread::current().id())).unwrap();
            }));
        }
        store.stop();

        let ran: Vec<_> = rx.try_iter().collect();
        assert_eq!(ran.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2]);
        assert!(ran.iter().all(|(_, thread)| *thread != caller));
    }

    #[test]
    fn stop_returns_within_a_second_when_a_job_hangs() {
        let dir = TempDir::new();
        let store = open(&dir);
        let (release, wait) = mpsc::channel::<()>();
        store.run(Box::new(move || {
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }));
        let start = Instant::now();
        store.stop();
        assert!(
            start.elapsed() < Duration::from_millis(1_500),
            "{:?}",
            start.elapsed()
        );
        drop(release);
    }

    #[test]
    fn without_a_root_nothing_is_written() {
        let store = Store::start_in(None);
        assert_eq!(store.load_settings(), Settings::default());
        store.save_settings(Settings::default());
        store.append_history("1".into());
        store.stop();
    }

    const NOW: u64 = 1_795_478_400_000;

    fn sample(at: u64, percent: u8) -> Sample {
        Sample {
            at_unix_ms: at,
            key: DeviceKey("logi:4082:1".into()),
            level: Some(Level::Percent(percent)),
            charge: Charge::Discharging,
            presence: Presence::Online,
            millivolts: None,
            source: Source::Query,
        }
    }

    fn lines(samples: &[&Sample]) -> String {
        samples.iter().map(|s| s.to_line() + "\n").collect()
    }

    #[test]
    fn history_loads_the_last_30_days_and_prunes_the_rest_on_the_writer() {
        let dir = TempDir::new();
        let file = dir.path().join("history.tsv");
        let old = sample(NOW - KEEP_MS - 1, 95);
        let first = sample(NOW - KEEP_MS, 90);
        let second = sample(NOW - 1_000, 80);
        let torn = sample(NOW - 500, 79).to_line();
        let text = format!(
            "{}garbage\n{}{}",
            lines(&[&old, &first]),
            lines(&[&second]),
            &torn[..torn.len() / 2]
        );
        fs::write(&file, &text).unwrap();
        let store = open(&dir);

        let (release, wait) = mpsc::channel::<()>();
        store.run(Box::new(move || {
            let _ = wait.recv_timeout(Duration::from_secs(5));
        }));

        assert_eq!(store.load_history(NOW), [first.clone(), second.clone()]);
        assert_eq!(fs::read_to_string(&file).unwrap(), text);

        let third = sample(NOW, 78);
        store.append_history(third.to_line());
        drop(release);
        store.stop();

        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            lines(&[&first, &second, &third])
        );
        assert!(!dir.path().join("history.tsv.tmp").exists());
    }

    #[test]
    fn clean_history_is_not_rewritten() {
        let dir = TempDir::new();
        let file = dir.path().join("history.tsv");
        let text = lines(&[&sample(NOW - 2_000, 90), &sample(NOW - 1_000, 89)]);
        fs::write(&file, &text).unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let store = open(&dir);
        assert_eq!(store.load_history(NOW).len(), 2);
        store.stop();

        assert_eq!(fs::read_to_string(&file).unwrap(), text);
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), modified);
    }

    #[test]
    fn unparseable_history_is_set_aside_before_the_prune() {
        let dir = TempDir::new();
        let file = dir.path().join("history.tsv");
        let bad = dir.path().join("history.tsv.bad");
        fs::write(&bad, "an older copy").unwrap();
        let kept = sample(NOW - 1_000, 80);
        let text = format!("{}from a later version\n", lines(&[&kept]));
        fs::write(&file, &text).unwrap();
        let store = open(&dir);
        assert_eq!(store.load_history(NOW), std::slice::from_ref(&kept));
        store.stop();

        assert_eq!(fs::read_to_string(&bad).unwrap(), text);
        assert_eq!(fs::read_to_string(&file).unwrap(), lines(&[&kept]));
    }

    #[test]
    fn future_history_is_set_aside_before_the_prune() {
        let dir = TempDir::new();
        let file = dir.path().join("history.tsv");

        let ahead = sample(NOW + 60 * 60 * 1000, 80);
        let future = sample(NOW + 2 * 24 * 60 * 60 * 1000, 70);
        let text = lines(&[&ahead, &future]);
        fs::write(&file, &text).unwrap();
        let store = open(&dir);
        assert_eq!(store.load_history(NOW), std::slice::from_ref(&ahead));
        store.stop();

        assert_eq!(
            fs::read_to_string(dir.path().join("history.tsv.bad")).unwrap(),
            text
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), lines(&[&ahead]));
    }

    #[test]
    fn old_samples_and_a_torn_last_line_are_pruned_without_a_copy() {
        let dir = TempDir::new();
        let file = dir.path().join("history.tsv");
        let kept = sample(NOW - 1_000, 80);
        let torn = sample(NOW - 500, 79).to_line();
        let text = format!(
            "{}{}",
            lines(&[&sample(NOW - KEEP_MS - 1, 95), &kept]),
            &torn[..torn.len() / 2]
        );
        fs::write(&file, &text).unwrap();
        let store = open(&dir);
        assert_eq!(store.load_history(NOW), std::slice::from_ref(&kept));
        store.stop();

        assert_eq!(fs::read_to_string(&file).unwrap(), lines(&[&kept]));
        assert!(!dir.path().join("history.tsv.bad").exists());
    }

    #[test]
    fn missing_or_unreadable_history_is_empty_and_kept() {
        let dir = TempDir::new();
        let store = open(&dir);
        assert!(store.load_history(NOW).is_empty());

        assert!(store.history_loaded());
        store.stop();
        assert!(!dir.path().join("history.tsv").exists());

        let file = dir.path().join("history.tsv");
        let text = format!("garbage\n{}", lines(&[&sample(NOW, 90)]));
        fs::write(&file, &text).unwrap();
        let store = open(&dir);
        let held = hold(&file, 0);
        assert!(store.load_history(NOW).is_empty());
        assert!(!store.history_loaded());
        drop(held);
        store.stop();
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }

    #[test]
    fn without_a_root_history_is_empty() {
        let store = Store::start_in(None);
        assert!(store.load_history(NOW).is_empty());
        store.stop();
    }
}
