// SPDX-License-Identifier: Apache-2.0
//! Reading a small file in a folder the person chose (a shared Space's
//! `space.json`), with a deadline.
//!
//! Such a folder can sit on a cloud drive. There an `open` can block with no
//! end (the drive's file provider never answers the daemon), and a blocked
//! read held every request that asked which Spaces are shared, one worker at
//! a time, until none answered. Here the read runs on its own thread; the
//! caller waits at most the deadline, then gets
//! [`std::io::ErrorKind::TimedOut`] (which a shared Space's reader treats as
//! it treats an unplugged drive: the Space counts as shared).
//!
//! [`read`] is for every caller that writes the file back or decides on it
//! (a member added, a folder checked before joining): it never gets anything
//! but what the folder answered. [`read_or_last`] is only for saying whether
//! a Space is shared and how it looks: when the folder does not answer, it
//! gets the file as this daemon last read it, for at most
//! [`LAST_READ_KEEP`] after that read. That keeps a folder that stops
//! answering for a moment from flipping a personal Space to shared and back,
//! dropping its rules from tool files in between. Members can join from
//! other computers meanwhile, which this computer cannot see while the
//! folder does not answer; so past [`LAST_READ_KEEP`] the copy no longer
//! counts and the Space counts as shared again.
//!
//! A read past its deadline is shared: a caller that comes while it is still
//! blocked starts no read of its own and returns at once, so a file that
//! never answers holds no caller longer than the deadline. It is tried
//! again with one fresh read after 30 s, then after twice as long each time
//! (up to 8 minutes), one thread per try, and never more than 8 blocked
//! reads of one file at once. A blocked `open` cannot be stopped, so when
//! all 8 never return (about half an hour of a folder that never answers)
//! the file stays not reachable until one does or Wenlan restarts; that is
//! logged once. A read still within its
//! deadline, of a folder that answers, is not shared, so no caller gets an
//! answer read before it asked. A read that answers after its callers gave up still counts: it
//! updates the last read copy and whether the folder answers. The folder is
//! logged once when it stops answering and once when it answers again,
//! without its path.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// How long one read may take before the folder counts as not reachable.
///
/// Longer in tests: a busy test machine's disk can hold a read past 2 s, and
/// tests of folders that do answer must not see one as unreachable.
pub const FOLDER_READ_WAIT: Duration =
    Duration::from_secs(if cfg!(any(test, feature = "patient-folder-reads")) {
        10
    } else {
        2
    });

/// How long after its last answer a folder's last read copy may stand in
/// for it ([`read_or_last`]).
pub const LAST_READ_KEEP: Duration = Duration::from_secs(10 * 60);

/// How old a read that never returned may get before the next caller starts
/// a fresh one in its place.
const PROBE_AGAIN: Duration = Duration::from_secs(30);

/// What a read returns when the folder did not answer in time.
pub const NOT_REACHABLE: &str = "the folder did not answer in time";

type Outcome = Result<Vec<u8>, (io::ErrorKind, String)>;

struct Slot {
    started: Instant,
    done: Mutex<Option<Outcome>>,
    ready: Condvar,
}

struct LastRead {
    bytes: Vec<u8>,
    at: Instant,
}

fn in_flight() -> &'static Mutex<HashMap<PathBuf, Arc<Slot>>> {
    static IN_FLIGHT: OnceLock<Mutex<HashMap<PathBuf, Arc<Slot>>>> = OnceLock::new();
    IN_FLIGHT.get_or_init(Default::default)
}

fn last_read() -> &'static Mutex<HashMap<PathBuf, LastRead>> {
    static LAST_READ: OnceLock<Mutex<HashMap<PathBuf, LastRead>>> = OnceLock::new();
    LAST_READ.get_or_init(Default::default)
}

/// How many reads of a file in a row were replaced while still stuck.
fn stuck_probes() -> &'static Mutex<HashMap<PathBuf, u32>> {
    static STUCK_PROBES: OnceLock<Mutex<HashMap<PathBuf, u32>>> = OnceLock::new();
    STUCK_PROBES.get_or_init(Default::default)
}

/// How long a stuck read of `path` stands before the next caller tries a
/// fresh one: `first`, doubled for each try in a row that got stuck too (up
/// to 16 times `first`).
fn probe_interval(path: &Path, first: Duration) -> Duration {
    let tries = stuck_probes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(path)
        .copied()
        .unwrap_or(0);
    first.saturating_mul(1 << tries.min(4))
}

/// How many reads of one file may be blocked at once.
const MAX_READERS: usize = 8;

/// Reads of each file that have begun and not returned.
fn readers() -> &'static Mutex<HashMap<PathBuf, usize>> {
    static READERS: OnceLock<Mutex<HashMap<PathBuf, usize>>> = OnceLock::new();
    READERS.get_or_init(Default::default)
}

fn reader_ended(path: &Path) {
    let mut readers = readers().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(reading) = readers.get_mut(path) {
        // One past the most means "at the most, and said so".
        *reading = (*reading).min(MAX_READERS).saturating_sub(1);
        if *reading == 0 {
            readers.remove(path);
        }
    }
}

/// One read in flight; counted down when its thread ends, a panic included.
struct Reading(PathBuf);

impl Drop for Reading {
    fn drop(&mut self) {
        reader_ended(&self.0);
    }
}

fn not_answering() -> &'static Mutex<HashSet<PathBuf>> {
    static NOT_ANSWERING: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    NOT_ANSWERING.get_or_init(Default::default)
}

/// The bytes of `path`, or [`NOT_REACHABLE`] as a `TimedOut` error once
/// `wait` has passed since the read of this file began.
pub fn read(path: &Path, wait: Duration) -> io::Result<Vec<u8>> {
    read_with(path, wait, None, |path| std::fs::read(path))
}

/// [`read`], except that when the folder does not answer in time it returns
/// the bytes this daemon last read from `path`, if that read answered less
/// than [`LAST_READ_KEEP`] ago. Only for saying whether a Space is shared
/// and how it looks; never for a copy that is written back.
pub fn read_or_last(path: &Path, wait: Duration) -> io::Result<Vec<u8>> {
    read_with(path, wait, Some(LAST_READ_KEEP), |path| std::fs::read(path))
}

/// Whether `path` is a folder, asked with the same deadline as [`read`].
pub fn is_dir(path: &Path, wait: Duration) -> io::Result<bool> {
    answer(path, wait, false, |path| {
        std::fs::metadata(path).map(|meta| vec![u8::from(meta.is_dir())])
    })
    .map(|answer| answer == [1])
}

/// [`read`] (`keep` is `None`) or [`read_or_last`] with the blocking read
/// and how long a last read copy is kept given, so a test can stand in for
/// a drive that never answers on every platform.
pub(crate) fn read_with(
    path: &Path,
    wait: Duration,
    keep: Option<Duration>,
    open: impl FnOnce(&Path) -> io::Result<Vec<u8>> + Send + 'static,
) -> io::Result<Vec<u8>> {
    match answer(path, wait, true, open) {
        Err(error) if error.kind() == io::ErrorKind::TimedOut => {
            let kept = keep.and_then(|keep| {
                last_read()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(path)
                    .filter(|last| last.at.elapsed() <= keep)
                    .map(|last| last.bytes.clone())
            });
            kept.ok_or(error)
        }
        other => other,
    }
}

/// One answer for `path` within `wait`. A read already in flight is shared
/// only when it is stuck, and then its answer is not this caller's.
/// The reading thread records what the folder answered, even when no caller
/// is still waiting; `remember` keeps the bytes as the last read copy.
fn answer(
    path: &Path,
    wait: Duration,
    remember: bool,
    open: impl FnOnce(&Path) -> io::Result<Vec<u8>> + Send + 'static,
) -> io::Result<Vec<u8>> {
    answer_with(path, wait, PROBE_AGAIN, remember, open)
}

fn answer_with(
    path: &Path,
    wait: Duration,
    probe_again: Duration,
    remember: bool,
    open: impl FnOnce(&Path) -> io::Result<Vec<u8>> + Send + 'static,
) -> io::Result<Vec<u8>> {
    let (slot, shared) = {
        let mut flights = in_flight().lock().unwrap_or_else(PoisonError::into_inner);
        // Only a read already past its deadline is shared: it is stuck, and
        // its callers return at once. A read still within its deadline may
        // have begun before the file was last written, so a caller that comes
        // then starts its own and always gets what the folder holds now.
        // One past [`PROBE_AGAIN`] is replaced by a fresh read: a single
        // `open` that never returns must not keep the file out of reach once
        // the folder answers again.
        // While the folder is known not to answer, even a young read (the
        // probe) is shared, so each try costs one thread; and each try that
        // gets stuck doubles the time to the next (up to 8 minutes).
        let known_stuck = not_reachable(path);
        let every = probe_interval(path, probe_again);
        let stuck = flights.get(path).filter(|slot| {
            let age = slot.started.elapsed();
            age < every && (age >= wait || known_stuck)
        });
        match stuck {
            Some(slot) => (Arc::clone(slot), true),
            None => {
                // A blocked `open` cannot be stopped, so the reads of one
                // file that have not returned are counted: at the most
                // [`MAX_READERS`], then no more are started until one ends.
                {
                    let mut readers = readers().lock().unwrap_or_else(PoisonError::into_inner);
                    let reading = readers.entry(path.to_path_buf()).or_default();
                    if *reading >= MAX_READERS {
                        if *reading == MAX_READERS {
                            // Marked so this is said once, not on every call.
                            *reading += 1;
                            log::warn!(
                                "[spaces] {MAX_READERS} reads of a shared folder never returned; it stays not reachable until one does or Wenlan restarts"
                            );
                        }
                        return Err(io::Error::new(io::ErrorKind::TimedOut, NOT_REACHABLE));
                    }
                    *reading += 1;
                }
                let slot = Arc::new(Slot {
                    started: Instant::now(),
                    done: Mutex::new(None),
                    ready: Condvar::new(),
                });
                let owned = path.to_path_buf();
                let reader = Arc::clone(&slot);
                std::thread::Builder::new()
                    .name("wenlan-folder-read".into())
                    .spawn(move || {
                        // Counted down however this thread ends.
                        let _reading = Reading(owned.clone());
                        let outcome =
                            open(&owned).map_err(|error| (error.kind(), error.to_string()));
                        // Taken out before its answer shows, so no later
                        // caller is handed an answer read before it asked.
                        {
                            let mut flights =
                                in_flight().lock().unwrap_or_else(PoisonError::into_inner);
                            if flights
                                .get(&owned)
                                .is_some_and(|current| Arc::ptr_eq(current, &reader))
                            {
                                flights.remove(&owned);
                            }
                        }
                        {
                            // Settled under `done`, so a caller that timed
                            // out on this read cannot mark the folder as not
                            // answering after it answered.
                            let mut done =
                                reader.done.lock().unwrap_or_else(PoisonError::into_inner);
                            settle(&owned, &outcome, remember);
                            *done = Some(outcome);
                        }
                        reader.ready.notify_all();
                    })
                    .inspect_err(|_| reader_ended(path))?;
                // The oldest read stays the one a stuck file's callers share,
                // until it is old enough to be tried again.
                let keep = flights
                    .get(path)
                    .is_some_and(|held| held.started.elapsed() < every);
                if !keep
                    && flights
                        .insert(path.to_path_buf(), Arc::clone(&slot))
                        .is_some()
                {
                    *stuck_probes()
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .entry(path.to_path_buf())
                        .or_default() += 1;
                }
                (slot, false)
            }
        }
    };
    // A caller that shares a read never waits on it.
    let left = if shared {
        Duration::ZERO
    } else {
        wait.saturating_sub(slot.started.elapsed())
    };
    let done = slot.done.lock().unwrap_or_else(PoisonError::into_inner);
    let (done, _) = slot
        .ready
        .wait_timeout_while(done, left, |done| done.is_none())
        .unwrap_or_else(PoisonError::into_inner);
    // A shared read began before this caller asked, so its answer is never
    // this caller's: the next call starts a read of its own.
    match done.as_ref().filter(|_| !shared) {
        Some(Ok(bytes)) => Ok(bytes.clone()),
        Some(Err((kind, message))) => Err(io::Error::new(*kind, message.clone())),
        None => {
            if done.is_none()
                && not_answering()
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(path.to_path_buf())
            {
                log::warn!(
                    "[spaces] a shared folder did not answer in {} ms; it counts as not reachable until it does",
                    wait.as_millis()
                );
            }
            Err(io::Error::new(io::ErrorKind::TimedOut, NOT_REACHABLE))
        }
    }
}

/// What the folder answered, recorded by the thread that read it.
fn settle(path: &Path, outcome: &Outcome, remember: bool) {
    stuck_probes()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(path);
    if not_answering()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(path)
    {
        log::info!("[spaces] a shared folder answers again");
    }
    let mut last = last_read().lock().unwrap_or_else(PoisonError::into_inner);
    match outcome {
        Ok(bytes) if remember => {
            last.insert(
                path.to_path_buf(),
                LastRead {
                    bytes: bytes.clone(),
                    at: Instant::now(),
                },
            );
        }
        Ok(_) => {}
        Err(_) => {
            last.remove(path);
        }
    }
}

/// Whether the last read of `path` ran out of time and none has answered
/// since.
pub fn not_reachable(path: &Path) -> bool {
    not_answering()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    fn stuck(
        started: &Arc<AtomicUsize>,
        held: &Arc<Mutex<mpsc::Receiver<()>>>,
        bytes: &'static [u8],
    ) -> impl FnOnce(&Path) -> io::Result<Vec<u8>> + Send + 'static {
        let started = Arc::clone(started);
        let held = Arc::clone(held);
        move |_: &Path| {
            started.fetch_add(1, Ordering::SeqCst);
            let _ = held.lock().unwrap().recv();
            Ok(bytes.to_vec())
        }
    }

    fn wait_until_settled(path: &Path) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while in_flight().lock().unwrap().contains_key(path) || not_reachable(path) {
            assert!(Instant::now() < deadline, "the stuck read never ended");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A read that never returns is given up at the deadline, later calls
    /// for the same file return at once without starting another read, and
    /// once it answers the file reads normally again.
    #[test]
    fn a_read_that_never_returns_is_given_up_and_never_piles_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.json");
        let started = Arc::new(AtomicUsize::new(0));
        let (release, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));

        let begin = Instant::now();
        let error = read_with(
            &path,
            Duration::from_millis(200),
            Some(LAST_READ_KEEP),
            stuck(&started, &held, b"{}"),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(begin.elapsed() < Duration::from_secs(5));
        assert!(not_reachable(&path));

        // While it is still blocked, more calls start no read and return at
        // once.
        let again = Instant::now();
        for _ in 0..20 {
            let error = read_with(
                &path,
                Duration::from_millis(200),
                Some(LAST_READ_KEEP),
                stuck(&started, &held, b"{}"),
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }
        assert!(
            again.elapsed() < Duration::from_millis(500),
            "{:?}",
            again.elapsed()
        );
        assert_eq!(started.load(Ordering::SeqCst), 1);

        // The drive answers: the stuck read ends, the next one is fresh.
        release.send(()).unwrap();
        wait_until_settled(&path);
        assert!(!not_reachable(&path));
        let bytes = read_with(&path, Duration::from_secs(5), None, |_| Ok(b"ok".to_vec())).unwrap();
        assert_eq!(bytes, b"ok");
    }

    /// A read that answers after every caller gave up still counts: the
    /// folder answers again, and its bytes are the last read copy at once.
    /// A caller that writes the file back never gets that copy, and the copy
    /// stops counting once it is older than the keep time.
    #[test]
    fn a_late_answer_is_kept_and_never_given_to_a_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.json");
        let started = Arc::new(AtomicUsize::new(0));
        let (release, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));

        let error = read_with(
            &path,
            Duration::from_millis(100),
            Some(LAST_READ_KEEP),
            stuck(&started, &held, b"late"),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(not_reachable(&path));

        // Nobody waits now; the drive answers.
        release.send(()).unwrap();
        wait_until_settled(&path);
        assert!(!not_reachable(&path));

        // The drive stops answering again.
        let (_keep, held_again) = mpsc::channel::<()>();
        let held_again = Arc::new(Mutex::new(held_again));
        let begin = Instant::now();
        let cached = read_with(
            &path,
            Duration::from_millis(100),
            Some(LAST_READ_KEEP),
            stuck(&started, &held_again, b"never"),
        )
        .unwrap();
        assert_eq!(cached, b"late");
        assert!(begin.elapsed() < Duration::from_secs(2));
        assert!(not_reachable(&path));

        // A writer gets no copy, only that the folder did not answer.
        let error = read_with(
            &path,
            Duration::from_millis(100),
            None,
            stuck(&started, &held_again, b"never"),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);

        // A copy older than the keep time no longer counts.
        let error = read_with(
            &path,
            Duration::from_millis(100),
            Some(Duration::ZERO),
            stuck(&started, &held_again, b"never"),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        drop(_keep);
    }

    /// One read that never returns does not keep the file out of reach for
    /// good: once it is old enough, the next caller reads afresh.
    #[test]
    fn a_read_stuck_for_long_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.json");
        let started = Arc::new(AtomicUsize::new(0));
        let (_keep, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        let wait = Duration::from_millis(100);
        let error =
            answer_with(&path, wait, PROBE_AGAIN, true, stuck(&started, &held, b"x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        // Still young: shared, no new read.
        let error =
            answer_with(&path, wait, PROBE_AGAIN, true, |_| Ok(b"new".to_vec())).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        // Old enough: a fresh read, which answers.
        let bytes = answer_with(&path, Duration::from_secs(5), wait, true, |_| {
            Ok(b"new".to_vec())
        })
        .unwrap();
        assert_eq!(bytes, b"new");
        assert!(!not_reachable(&path));
        assert_eq!(started.load(Ordering::SeqCst), 1);
        assert_eq!(probe_interval(&path, wait), wait);

        // A try that gets stuck too doubles the time to the next, and while
        // the folder is known not to answer every caller shares the one try.
        let error = answer_with(&path, wait, wait, true, stuck(&started, &held, b"x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        std::thread::sleep(wait);
        let error = answer_with(&path, wait, wait, true, stuck(&started, &held, b"x")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        let deadline = Instant::now() + Duration::from_secs(5);
        while started.load(Ordering::SeqCst) < 3 {
            assert!(Instant::now() < deadline, "the second try never began");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(probe_interval(&path, wait), wait * 2);
        // Far from the next try: every caller shares the one in flight.
        let long = Duration::from_secs(60);
        for _ in 0..5 {
            let error =
                answer_with(&path, wait, long, true, stuck(&started, &held, b"x")).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }
        assert_eq!(started.load(Ordering::SeqCst), 3);
        drop(_keep);
    }

    /// A file that never answers holds a bounded number of blocked reads,
    /// however often and however long it is asked.
    #[test]
    fn a_file_that_never_answers_holds_a_bounded_number_of_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.json");
        let started = Arc::new(AtomicUsize::new(0));
        let (_keep, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        // Every call is old enough to try afresh: the worst case.
        for _ in 0..(MAX_READERS * 3) {
            let error = answer_with(
                &path,
                Duration::from_millis(5),
                Duration::ZERO,
                true,
                stuck(&started, &held, b"x"),
            )
            .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while started.load(Ordering::SeqCst) < MAX_READERS {
            assert!(Instant::now() < deadline, "the reads never began");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(started.load(Ordering::SeqCst), MAX_READERS);
        drop(_keep);
    }

    /// The stand-in above, for real: a FIFO with no writer blocks `open`
    /// as a cloud drive that never answers does.
    #[cfg(unix)]
    #[test]
    fn a_fifo_with_no_writer_counts_as_not_reachable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap();
        assert!(made.success());
        let begin = Instant::now();
        let error = read(&path, Duration::from_millis(200)).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
        assert!(begin.elapsed() < Duration::from_secs(5));
        // Free the blocked reader so the test leaves no thread behind.
        let _ = std::fs::OpenOptions::new().write(true).open(&path);
    }

    #[test]
    fn a_missing_file_is_not_found_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let error = read(&dir.path().join("space.json"), FOLDER_READ_WAIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(is_dir(dir.path(), FOLDER_READ_WAIT).unwrap());
        let error = is_dir(&dir.path().join("nothing"), FOLDER_READ_WAIT).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
