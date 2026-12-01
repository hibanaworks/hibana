//! Linux host I/O for the multiprocess TCP proof fixture. Each operation
//! retries the actual nonblocking descriptor after an asynchronous timer wake.
//! The same readiness tick covers child exits and elapsed monotonic timers.
#![deny(unsafe_code)]

use core::{
    future::poll_fn,
    task::{Context, Poll},
};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    process::{Child, Command, ExitStatus},
    sync::{Arc, Condvar, LazyLock, Mutex, mpsc},
    task::{Wake, Waker},
    thread,
    time::{Duration, Instant},
    vec::Vec,
};

struct LinuxDriver(thread::Thread);

impl Wake for LinuxDriver {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

struct Driver(Arc<LinuxDriver>);

pub fn driver() -> impl hibana_runtime::Driver {
    Driver(Arc::new(LinuxDriver(thread::current())))
}

impl hibana_runtime::Driver for Driver {
    fn waker(&self) -> Waker {
        Waker::from(self.0.clone())
    }

    fn wait(&mut self) {
        // A wake arriving before wait leaves an unpark token.
        thread::park();
    }
}

// One process-local clock wakes registered futures. It sleeps while idle and
// holds no socket, child, proof data, or reference into a cancelled future.
struct TickQueue {
    waiters: Mutex<Vec<Waker>>,
    changed: Condvar,
}

static TICK: LazyLock<Arc<TickQueue>> = LazyLock::new(|| {
    let queue = Arc::new(TickQueue {
        waiters: Mutex::new(Vec::new()),
        changed: Condvar::new(),
    });
    let timer = Arc::clone(&queue);
    thread::spawn(move || {
        loop {
            let guard = timer.waiters.lock().unwrap();
            drop(
                timer
                    .changed
                    .wait_while(guard, |waiters| waiters.is_empty())
                    .unwrap(),
            );
            thread::sleep(Duration::from_millis(1));
            let waiters = core::mem::take(&mut *timer.waiters.lock().unwrap());
            for waker in waiters {
                waker.wake();
            }
        }
    });
    queue
});

fn on_next_tick<T>(cx: &Context<'_>) -> Poll<T> {
    let mut waiters = TICK.waiters.lock().unwrap();
    if !waiters.iter().any(|prior| prior.will_wake(cx.waker())) {
        waiters.push(cx.waker().clone());
        TICK.changed.notify_one();
    }
    Poll::Pending
}

async fn retry_io<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    poll_fn(|cx| {
        loop {
            match attempt() {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return on_next_tick(cx),
                result => return Poll::Ready(result),
            }
        }
    })
    .await
}

pub async fn sleep(duration: Duration) -> io::Result<()> {
    let start = Instant::now();
    poll_fn(|cx| {
        if start.elapsed() >= duration {
            Poll::Ready(Ok(()))
        } else {
            on_next_tick(cx)
        }
    })
    .await
}

pub async fn deadline<T, E: From<io::Error>>(duration: Duration) -> Result<T, E> {
    sleep(duration).await?;
    Err(io::Error::from(io::ErrorKind::TimedOut).into())
}

pub enum Io {
    Socket(TcpStream),
    Pipe(File),
}

impl Io {
    pub async fn connect(address: SocketAddr) -> io::Result<Self> {
        // Connecting can block even on loopback under backlog pressure.
        // The helper owns only the in-progress socket. All protocol reads
        // and writes stay on the polling thread and stop on cancellation.
        let (sender, receiver) = mpsc::channel();
        thread::Builder::new().spawn(move || {
            let _ = sender.send(TcpStream::connect_timeout(&address, Duration::from_secs(5)));
        })?;
        let socket = poll_fn(|cx| match receiver.try_recv() {
            Ok(result) => Poll::Ready(result),
            Err(mpsc::TryRecvError::Empty) => on_next_tick(cx),
            Err(mpsc::TryRecvError::Disconnected) => Poll::Ready(Err(io::Error::other(
                "TCP connector exited before returning a socket",
            ))),
        })
        .await?;
        socket.set_nonblocking(true)?;
        Ok(Self::Socket(socket))
    }

    pub async fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        retry_io(|| match self {
            Self::Socket(socket) => socket.read(bytes),
            Self::Pipe(pipe) => pipe.read(bytes),
        })
        .await
    }

    pub async fn write_all(&mut self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let written = retry_io(|| match self {
                Self::Socket(socket) => socket.write(bytes),
                Self::Pipe(pipe) => pipe.write(bytes),
            })
            .await?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            bytes = &bytes[written..];
        }
        Ok(())
    }
}

pub struct Process(Child);

impl Process {
    pub fn spawn(command: &mut Command) -> io::Result<Self> {
        command.spawn().map(Self)
    }

    pub fn io(&mut self) -> io::Result<(Io, Io)> {
        let input = self.0.stdin.take().ok_or(io::ErrorKind::InvalidInput)?;
        let output = self.0.stdout.take().ok_or(io::ErrorKind::InvalidInput)?;
        // Reopen just these owned Linux pipe ends with independent flags.
        // This leaves the child's own descriptor mode unchanged.
        let pipe = |fd, write: bool| {
            OpenOptions::new()
                .read(!write)
                .write(write)
                .custom_flags(libc::O_NONBLOCK)
                .open(std::format!("/proc/self/fd/{fd}"))
                .map(Io::Pipe)
        };
        Ok((
            pipe(input.as_raw_fd(), true)?,
            pipe(output.as_raw_fd(), false)?,
        ))
    }

    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        drop(self.0.stdin.take());
        poll_fn(|cx| match self.0.try_wait() {
            Ok(None) => on_next_tick(cx),
            Ok(Some(status)) => Poll::Ready(Ok(status)),
            Err(error) => Poll::Ready(Err(error)),
        })
        .await
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if let Ok(Some(_)) = self.0.try_wait() {
            return;
        }
        // A child can exit between the status check and kill.
        let _ = self.0.kill();
        self.0.wait().expect("reap the TCP fixture child");
    }
}
