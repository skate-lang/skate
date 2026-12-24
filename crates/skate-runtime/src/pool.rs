//! The worker pool: OS threads that take fully read requests, the
//! events of the connections the server holds, and the tasks the
//! program asked for, from one bounded queue and run them.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use tokio::sync::oneshot;

use skate_log::{Entry, Level, Log};

use crate::{Answer, Current, Event, EventReply, Handler, Outcome, Reply, Request, Response, Task};

/// Each worker's stack: the VM's interpreter loop nests for natives that
/// call back into Skate.
const STACK: usize = 16 * 1024 * 1024;

/// How long a worker above the minimum may wait for work before it
/// stops.
const IDLE: Duration = Duration::from_secs(10);

/// A request waiting for a worker.
pub(crate) struct Job {
    pub request: Request,
    pub queued: Instant,
    pub reply: oneshot::Sender<Answer>,
    /// Set when the I/O side gave up waiting for the reply: the worker
    /// running it was replaced, and stops once it finishes.
    pub abandoned: Arc<AtomicBool>,
}

/// An event of a held connection waiting for a worker. It runs on the
/// handler that accepted the connection, whatever is current now
/// (decisions: *WebSockets and pub/sub*, 18).
pub(crate) struct EventJob {
    pub event: Event,
    pub handler: Arc<Box<dyn Handler>>,
    pub reply: oneshot::Sender<Outcome>,
    /// Set when the connection gave up waiting for the reply: the worker
    /// running it was replaced, and stops once it finishes.
    pub abandoned: Arc<AtomicBool>,
}

/// What waits in the queue: a request, a held connection's event, or a
/// task.
enum Work {
    Request(Job),
    Event(EventJob),
    Task(Task),
}

pub(crate) struct Pool {
    /// Taken at shutdown, so the workers finish the queue and stop.
    sender: Mutex<Option<Sender<Work>>>,
    receiver: Receiver<Work>,
    current: Arc<Current>,
    wait: Duration,
    minimum: usize,
    maximum: usize,
    alive: AtomicUsize,
    busy: AtomicUsize,
    /// Workers replaced while stuck in a request, still finishing it.
    stuck: AtomicUsize,
    threads: Mutex<Vec<JoinHandle<()>>>,
    next: AtomicUsize,
    log: Arc<Log>,
}

impl Pool {
    pub fn start(
        server: &skate_config::ServerSettings,
        current: Arc<Current>,
        log: Arc<Log>,
    ) -> std::io::Result<Arc<Pool>> {
        let (sender, receiver) = crossbeam_channel::bounded(server.queue.capacity);
        let pool = Arc::new(Pool {
            sender: Mutex::new(Some(sender)),
            receiver,
            current,
            wait: server.queue.wait,
            minimum: server.workers.minimum(),
            maximum: server.workers.maximum(),
            alive: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
            stuck: AtomicUsize::new(0),
            threads: Mutex::new(Vec::new()),
            next: AtomicUsize::new(0),
            log,
        });
        for _ in 0..pool.minimum {
            pool.alive.fetch_add(1, Ordering::SeqCst);
            pool.spawn()?;
        }
        pool.current.attach(&pool);
        Ok(pool)
    }

    /// Queues a job. Returns `false` when the queue is full or closed.
    pub fn submit(self: &Arc<Self>, job: Job) -> bool {
        let queued = self
            .sender()
            .is_some_and(|sender| sender.try_send(Work::Request(job)).is_ok());
        if queued {
            self.grow();
        }
        queued
    }

    /// Queues a held connection's event, or gives it back when the queue
    /// is full or closed (boxed: an event is large, and given back only
    /// when the queue is).
    pub fn submit_event(self: &Arc<Self>, job: EventJob) -> Result<(), Box<EventJob>> {
        let Some(sender) = self.sender() else {
            return Err(Box::new(job));
        };
        match sender.try_send(Work::Event(job)) {
            Ok(()) => {
                self.grow();
                Ok(())
            }
            Err(refused) => match refused.into_inner() {
                Work::Event(job) => Err(Box::new(job)),
                _ => unreachable!("an event was queued"),
            },
        }
    }

    /// Whether the pool has stopped taking work, for shutdown.
    pub fn stopped(&self) -> bool {
        self.sender().is_none()
    }

    /// The workers running, how many are busy, and how much work waits
    /// for one, for [`Counts`](crate::Counts).
    pub fn tally(&self) -> (usize, usize, usize) {
        (
            self.alive.load(Ordering::SeqCst),
            self.busy.load(Ordering::SeqCst),
            self.receiver.len(),
        )
    }

    /// Queues a task, or gives it back when the queue is full or closed.
    pub fn submit_task(self: &Arc<Self>, task: Task) -> Result<(), Task> {
        let Some(sender) = self.sender() else {
            return Err(task);
        };
        match sender.try_send(Work::Task(task)) {
            Ok(()) => {
                self.grow();
                Ok(())
            }
            Err(refused) => match refused.into_inner() {
                Work::Task(task) => Err(task),
                _ => unreachable!("a task was queued"),
            },
        }
    }

    /// Where work is queued, until the pool shuts down.
    fn sender(&self) -> Option<Sender<Work>> {
        self.sender.lock().expect("pool lock").clone()
    }

    /// Adds a worker when more requests wait than workers are idle, and
    /// the maximum allows.
    fn grow(self: &Arc<Self>) {
        let idle = self
            .alive
            .load(Ordering::SeqCst)
            .saturating_sub(self.busy.load(Ordering::SeqCst));
        if self.receiver.len() <= idle {
            return;
        }
        let added = change(&self.alive, |alive| {
            (alive < self.maximum).then_some(alive + 1)
        });
        if added && self.spawn().is_err() {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Replaces a worker stuck in a request past its limits, unless as
    /// many are stuck as the pool may have workers.
    pub fn replace_stuck(self: &Arc<Self>) {
        let replaced = change(&self.stuck, |stuck| {
            (stuck < self.maximum).then_some(stuck + 1)
        });
        if !replaced {
            self.log.line(
                Level::Error,
                &format!("{} workers are stuck; not replacing more", self.maximum),
            );
            return;
        }
        self.alive.fetch_add(1, Ordering::SeqCst);
        if self.spawn().is_err() {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn spawn(self: &Arc<Self>) -> std::io::Result<()> {
        let pool = Arc::clone(self);
        let number = self.next.fetch_add(1, Ordering::SeqCst);
        // Made before the thread starts, so a handler replaced while
        // it starts still notifies it.
        let replaced = self.current.notify_replaced();
        let handle = std::thread::Builder::new()
            .name(format!("skate-worker-{number}"))
            .stack_size(STACK)
            .spawn(move || pool.work(&replaced))?;
        let mut threads = self.threads.lock().expect("pool lock");
        threads.retain(|thread| !thread.is_finished());
        threads.push(handle);
        Ok(())
    }

    fn work(self: &Arc<Self>, replaced: &Receiver<()>) {
        loop {
            let work = crossbeam_channel::select! {
                recv(self.receiver) -> work => match work {
                    Ok(work) => work,
                    Err(_) => break,
                },
                // A reload: the old handler's copies go now, rather than
                // at this thread's next request.
                recv(replaced) -> _ => {
                    self.current.get().settle();
                    continue;
                }
                default(IDLE) => {
                    let stop = change(&self.alive, |alive| {
                        (alive > self.minimum).then(|| alive - 1)
                    });
                    if stop {
                        return;
                    }
                    continue;
                }
            };
            let job = match work {
                Work::Request(job) => job,
                Work::Event(job) => {
                    self.busy.fetch_add(1, Ordering::SeqCst);
                    self.grow();
                    let abandoned = Arc::clone(&job.abandoned);
                    self.event(job);
                    self.busy.fetch_sub(1, Ordering::SeqCst);
                    if abandoned.load(Ordering::SeqCst) {
                        // Replaced while running: the replacement took
                        // this worker's place.
                        self.stuck.fetch_sub(1, Ordering::SeqCst);
                        break;
                    }
                    continue;
                }
                Work::Task(task) => {
                    self.busy.fetch_add(1, Ordering::SeqCst);
                    self.grow();
                    self.run_task(task);
                    self.busy.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
            };
            self.busy.fetch_add(1, Ordering::SeqCst);
            self.grow();
            let abandoned = Arc::clone(&job.abandoned);
            self.run(job);
            self.busy.fetch_sub(1, Ordering::SeqCst);
            if abandoned.load(Ordering::SeqCst) {
                // Replaced while running: the replacement took this
                // worker's place.
                self.stuck.fetch_sub(1, Ordering::SeqCst);
                break;
            }
        }
        self.alive.fetch_sub(1, Ordering::SeqCst);
    }

    fn run(&self, job: Job) {
        // The client went away while the request waited.
        if job.reply.is_closed() {
            return;
        }
        if job.queued.elapsed() > self.wait {
            // Refused by the server, so always logged (see `refused` in
            // `listen`): the app never saw it.
            let message = format!(
                "{} 503 {}ms: waited longer than server.queue.wait ({}) for a worker",
                job.request.line(),
                job.request.arrived.elapsed().as_millis(),
                skate_config::show_duration(self.wait)
            );
            self.log
                .write(&Entry::new(Level::Error, &message).reference(&job.request.reference));
            let _ = job.reply.send(Answer {
                response: busy(),
                handler: None,
            });
            return;
        }
        let handler = self.current.get();
        let (line, reference) = (job.request.line(), job.request.reference.clone());
        let arrived = job.request.arrived;
        let reply = Reply::new(job.reply, Arc::clone(&handler));
        // A panic drops the reply unsent: the client gets 500.
        let run = std::panic::AssertUnwindSafe(|| handler.handle(job.request, reply));
        if std::panic::catch_unwind(run).is_err() {
            let message = format!(
                "{line} 500 {}ms: a bug in Skate stopped the request",
                arrived.elapsed().as_millis()
            );
            self.log
                .write(&Entry::new(Level::Error, &message).reference(&reference));
        }
    }

    /// Runs a held connection's event. A panic drops the reply unsent,
    /// which is a failure: the connection is closed 1011.
    fn event(&self, job: EventJob) {
        // The connection gave up waiting for it.
        if job.reply.is_closed() {
            return;
        }
        let reference = job.event.reference.clone();
        let reply = EventReply::new(job.reply);
        let handler = job.handler;
        let event = job.event;
        let run = std::panic::AssertUnwindSafe(|| handler.event(event, reply));
        if std::panic::catch_unwind(run).is_err() {
            self.log.write(
                &Entry::new(Level::Error, "a bug in Skate stopped a WebSocket event")
                    .reference(&reference),
            );
        }
    }

    /// Runs a task on the handler it holds. A panic is a bug in Skate,
    /// and stops only the task.
    fn run_task(&self, task: Task) {
        let run = std::panic::AssertUnwindSafe(|| task.run());
        if std::panic::catch_unwind(run).is_err() {
            self.log.line(
                Level::Error,
                "a bug in Skate stopped a run the program asked for, such as a timer's",
            );
        }
    }

    /// Stops taking requests, lets the workers finish the queue, and
    /// waits for them until `deadline`. Returns whether they all stopped.
    pub fn shutdown(&self, deadline: Instant) -> bool {
        self.sender.lock().expect("pool lock").take();
        loop {
            let threads = std::mem::take(&mut *self.threads.lock().expect("pool lock"));
            let (done, running): (Vec<_>, Vec<_>) =
                threads.into_iter().partition(|thread| thread.is_finished());
            for thread in done {
                let _ = thread.join();
            }
            if running.is_empty() {
                return true;
            }
            self.threads.lock().expect("pool lock").extend(running);
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Changes `counter` as `f` says, unless `f` says no. Returns whether
/// it changed.
fn change(counter: &AtomicUsize, f: impl Fn(usize) -> Option<usize>) -> bool {
    let mut current = counter.load(Ordering::SeqCst);
    while let Some(next) = f(current) {
        match counter.compare_exchange(current, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
    false
}

/// The answer when no worker can take a request in time.
pub(crate) fn busy() -> Response {
    let mut response = Response::text(503, "Service Unavailable: the server is busy\n");
    response
        .headers
        .push(("retry-after".to_string(), "1".to_string()));
    response
}
