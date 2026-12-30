use std::{
    sync::{Mutex, mpsc},
    thread,
};

const CONCURRENT_CHECKS: usize = 32;

type Job = Box<dyn FnOnce() + Send>;

struct Pool {
    users: usize,
    threads: usize,
    idle: Vec<mpsc::Sender<Job>>,
}

// A metadata call can outlive both its timeout and the worker that requested it.
// Count that thread until it exits, even if another worker starts in the meantime.
static POOL: Mutex<Pool> = Mutex::new(Pool {
    users: 0,
    threads: 0,
    idle: Vec::new(),
});

pub(super) struct CheckPool;

impl CheckPool {
    pub(super) fn acquire() -> Self {
        POOL.lock().unwrap().users += 1;
        Self
    }

    pub(super) fn submit(&self, job: impl FnOnce() + Send + 'static) -> std::io::Result<bool> {
        let mut pool = POOL.lock().unwrap();
        if let Some(sender) = pool.idle.pop() {
            return Ok(sender.send(Box::new(job)).is_ok());
        }
        if pool.threads == CONCURRENT_CHECKS {
            return Ok(false);
        }
        thread::Builder::new()
            .name(format!("yard-file-watch-check-{}", pool.threads))
            .spawn(move || {
                let _thread = CheckThread;
                job();
                loop {
                    let (sender, receiver) = mpsc::channel::<Job>();
                    {
                        let mut pool = POOL.lock().unwrap();
                        if pool.users == 0 {
                            return;
                        }
                        pool.idle.push(sender);
                    }
                    let Ok(job) = receiver.recv() else {
                        return;
                    };
                    job();
                }
            })?;
        pool.threads += 1;
        Ok(true)
    }
}

impl Drop for CheckPool {
    fn drop(&mut self) {
        let mut pool = POOL.lock().unwrap();
        pool.users -= 1;
        if pool.users == 0 {
            pool.idle.clear();
        }
    }
}

struct CheckThread;

impl Drop for CheckThread {
    fn drop(&mut self) {
        POOL.lock().unwrap().threads -= 1;
    }
}
