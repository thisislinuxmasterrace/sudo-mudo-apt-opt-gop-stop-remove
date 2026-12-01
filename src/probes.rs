//! the volume probes of a file or tree erase: local snapshots on macos, shadow copies and bitlocker
//! on windows, btrfs and zfs snapshots on linux. they start before the walk, once per target
//! volume, on a small pool of threads, and are joined before anything is printed, so the preview,
//! the json document and the log see the same answers and no probe runs between writes. each tool
//! keeps its own limits (`advisory`), and a probe without an answer leaves its fact unknown.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use crate::storage::facts::Job;

/// at most this many probes run at once: enough to overlap the slow tools of a few volumes, few
/// enough that targets on many subvolumes of one filesystem do not start all their listings
/// together and push each other past the tools' time limits.
const WORKERS: usize = 4;

/// the probes started for one run.
#[must_use = "join the probes before the output"]
pub(crate) struct Running {
    threads: Vec<JoinHandle<()>>,
}

/// turns the volume details on for this run and starts one probe per distinct target volume.
pub(crate) fn start(paths: &[PathBuf]) -> Running {
    crate::storage::facts::set_volume_details(true);
    Running {
        threads: spawn(crate::storage::facts::detail_jobs(paths)),
    }
}

/// the workers take jobs from one queue until it is empty. no job waits on another job's answer,
/// so a reader that waits for a queued job always sees it run. a job that no worker takes, because
/// no thread could start, is dropped with the queue, which releases its claim: whoever needs that
/// answer then probes in its own thread.
fn spawn(jobs: Vec<Job>) -> Vec<JoinHandle<()>> {
    let workers = jobs.len().min(WORKERS);
    let queue = Arc::new(Mutex::new(jobs.into_iter()));
    (0..workers)
        .filter_map(|_| {
            let queue = Arc::clone(&queue);
            std::thread::Builder::new()
                .name("volume probe".to_owned())
                .spawn(move || {
                    loop {
                        // the lock is held only to take the next job, never while it runs.
                        let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                        let Some(job) = next else {
                            break;
                        };
                        job();
                    }
                })
                .ok()
        })
        .collect()
}

impl Running {
    /// waits for every probe. each is bounded by its tool's time limit.
    pub(crate) fn join(self) {
        for thread in self.threads {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn jobs_run_on_a_bounded_pool_and_join_waits_for_all() {
        let done = Arc::new(AtomicUsize::new(0));
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let jobs: Vec<Job> = (0..WORKERS * 3)
            .map(|_| {
                let (done, running, peak) =
                    (Arc::clone(&done), Arc::clone(&running), Arc::clone(&peak));
                Box::new(move || {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    running.fetch_sub(1, Ordering::SeqCst);
                    done.fetch_add(1, Ordering::SeqCst);
                }) as Job
            })
            .collect();
        let probes = Running {
            threads: spawn(jobs),
        };
        assert_eq!(probes.threads.len(), WORKERS);
        probes.join();
        assert_eq!(done.load(Ordering::SeqCst), WORKERS * 3);
        assert!(peak.load(Ordering::SeqCst) <= WORKERS);
    }

    #[test]
    fn fewer_jobs_than_workers_start_one_thread_each() {
        let done = Arc::new(AtomicUsize::new(0));
        let jobs: Vec<Job> = (0..2)
            .map(|_| {
                let done = Arc::clone(&done);
                Box::new(move || {
                    done.fetch_add(1, Ordering::SeqCst);
                }) as Job
            })
            .collect();
        let probes = Running {
            threads: spawn(jobs),
        };
        assert_eq!(probes.threads.len(), 2);
        probes.join();
        assert_eq!(done.load(Ordering::SeqCst), 2);
        assert!(spawn(Vec::new()).is_empty());
    }
}
