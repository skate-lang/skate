//! The I/O side: listens on TCP or a Unix socket, reads each request in
//! full, queues it for the pool and writes the reply.

use std::convert::Infallible;
use std::future::Future;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::server::graceful::GracefulShutdown;
use skate_config::Address;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, UnixListener};
use tokio::sync::oneshot;

use crate::pool::{Job, Pool, busy};
use skate_log::{Entry, Level};

use crate::{Current, GRACE, Request, Response, Settings};

/// How long a client may take to send a request's headers.
const HEADERS: Duration = Duration::from_secs(10);

/// Where the server is listening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bound {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

impl std::fmt::Display for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Bound::Tcp(address) => write!(f, "http://{address}"),
            Bound::Unix(path) => write!(f, "unix:{}", path.display()),
        }
    }
}

#[derive(Debug)]
pub enum ServeError {
    /// The address couldn't be listened on.
    Listen(String),
    /// The runtime's threads couldn't start.
    Start(std::io::Error),
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Listen(message) => write!(f, "{message}"),
            ServeError::Start(error) => write!(f, "the server's threads couldn't start: {error}"),
        }
    }
}

enum Listener {
    Tcp(TcpListener),
    Unix(UnixListener, PathBuf),
}

/// Serves until `shutdown` completes, then stops: no new connections,
/// running and waiting requests finish (up to the shutdown timeout), the
/// socket file is removed. `ready` is told where the server listens once
/// it does. Blocks the calling thread.
pub fn serve(
    settings: Settings,
    current: Arc<Current>,
    shutdown: impl Future<Output = ()> + Send + 'static,
    ready: impl FnOnce(&Bound),
) -> Result<(), ServeError> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("skate-io")
        .enable_all()
        .build()
        .map_err(ServeError::Start)?;
    let pool = Pool::start(&settings.server, current, Arc::clone(&settings.log))
        .map_err(ServeError::Start)?;
    let settings = Arc::new(settings);
    let listener = runtime.block_on(listen(&settings.server.address))?;
    let bound = match &listener {
        Listener::Tcp(tcp) => Bound::Tcp(
            tcp.local_addr()
                .map_err(|e| ServeError::Listen(e.to_string()))?,
        ),
        Listener::Unix(_, path) => Bound::Unix(path.clone()),
    };
    ready(&bound);

    let timeout = settings.server.shutdown_timeout;
    let log = Arc::clone(&settings.log);
    let deadline = runtime.block_on(accept(listener, Arc::clone(&pool), settings, shutdown));
    let deadline = deadline.unwrap_or_else(|| Instant::now() + timeout);
    if !pool.shutdown(deadline) {
        log.line(
            Level::Warning,
            "stopping with requests still running (shutdown_timeout passed)",
        );
    }
    if let Bound::Unix(path) = &bound {
        let _ = std::fs::remove_file(path);
    }
    runtime.shutdown_timeout(Duration::from_millis(100));
    Ok(())
}

async fn listen(address: &Address) -> Result<Listener, ServeError> {
    match address {
        Address::Tcp(address) => TcpListener::bind(address)
            .await
            .map(Listener::Tcp)
            .map_err(|error| ServeError::Listen(format!("couldn't listen on {address}: {error}"))),
        Address::Unix(path) => {
            remove_stale_socket(path)?;
            let listener = UnixListener::bind(path).map_err(|error| {
                ServeError::Listen(format!(
                    "couldn't listen on unix:{}: {error}",
                    path.display()
                ))
            })?;
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
            Ok(Listener::Unix(listener, path.clone()))
        }
    }
}

/// A socket file left by a server that stopped without removing it is
/// removed; one a running server answers on is in use.
fn remove_stale_socket(path: &Path) -> Result<(), ServeError> {
    if !path.exists() {
        return Ok(());
    }
    if std::os::unix::net::UnixStream::connect(path).is_ok() {
        return Err(ServeError::Listen(format!(
            "unix:{} is in use by another server",
            path.display()
        )));
    }
    std::fs::remove_file(path).map_err(|error| {
        ServeError::Listen(format!(
            "couldn't remove the old socket {}: {error}",
            path.display()
        ))
    })
}

/// Accepts connections until `shutdown`, then lets them finish. Returns
/// the deadline for the workers.
async fn accept(
    listener: Listener,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
    shutdown: impl Future<Output = ()>,
) -> Option<Instant> {
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = accept_one(&listener) => match accepted {
                Ok(Stream::Tcp(stream)) => connection(stream, &graceful, &pool, &settings),
                Ok(Stream::Unix(stream)) => connection(stream, &graceful, &pool, &settings),
                Err(error) => {
                    settings
                        .log
                        .line(Level::Warning, &format!("couldn't accept a connection: {error}"));
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        }
    }
    drop(listener);
    let timeout = settings.server.shutdown_timeout;
    let deadline = Instant::now() + timeout;
    if tokio::time::timeout(timeout, graceful.shutdown())
        .await
        .is_err()
    {
        settings.log.line(
            Level::Warning,
            "closing connections still open after shutdown_timeout",
        );
    }
    Some(deadline)
}

enum Stream {
    Tcp(tokio::net::TcpStream),
    Unix(tokio::net::UnixStream),
}

async fn accept_one(listener: &Listener) -> std::io::Result<Stream> {
    match listener {
        Listener::Tcp(tcp) => tcp.accept().await.map(|(stream, _)| Stream::Tcp(stream)),
        Listener::Unix(unix, _) => unix.accept().await.map(|(stream, _)| Stream::Unix(stream)),
    }
}

fn connection<S>(stream: S, graceful: &GracefulShutdown, pool: &Arc<Pool>, settings: &Arc<Settings>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (pool, settings) = (Arc::clone(pool), Arc::clone(settings));
    let service = service_fn(move |request| {
        let (pool, settings) = (Arc::clone(&pool), Arc::clone(&settings));
        async move { Ok::<_, Infallible>(respond(request, pool, settings).await) }
    });
    let connection = http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADERS)
        .serve_connection(TokioIo::new(stream), service);
    let connection = graceful.watch(connection);
    tokio::spawn(async move {
        let _ = connection.await;
    });
}

async fn respond(
    request: hyper::Request<Incoming>,
    pool: Arc<Pool>,
    settings: Arc<Settings>,
) -> hyper::Response<Full<Bytes>> {
    let arrived = Instant::now();
    let (parts, body) = request.into_parts();
    let limit = usize::try_from(settings.body).unwrap_or(usize::MAX);
    let read = tokio::time::timeout(settings.time, Limited::new(body, limit).collect()).await;
    let body = match read {
        Err(_) => {
            return reply(Response::text(
                408,
                "Request Timeout: the body took too long to arrive\n",
            ));
        }
        Ok(Err(error)) if error.downcast_ref::<LengthLimitError>().is_some() => {
            return reply(Response::text(413, "Content Too Large\n"));
        }
        Ok(Err(_)) => {
            return reply(Response::text(
                400,
                "Bad Request: the body couldn't be read\n",
            ));
        }
        Ok(Ok(collected)) => collected.to_bytes(),
    };
    // A body is bytes: `message.text()` reads it as text and says so
    // when it isn't UTF-8, so the server no longer refuses one.
    let body = body.to_vec();
    let request = Request {
        method: parts.method.to_string(),
        target: parts
            .uri
            .path_and_query()
            .map_or_else(|| parts.uri.path().to_string(), |p| p.to_string()),
        headers: parts
            .headers
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string(),
                    String::from_utf8_lossy(value.as_bytes()).into_owned(),
                )
            })
            .collect(),
        body,
        reference: skate_log::Reference::new(),
        arrived,
    };
    // Kept for the line about a request that never answers: the request
    // itself goes to the worker.
    let (line, reference) = (request.line(), request.reference.clone());
    let (sender, receiver) = oneshot::channel();
    let abandoned = Arc::new(AtomicBool::new(false));
    let job = Job {
        request,
        queued: Instant::now(),
        reply: sender,
        abandoned: Arc::clone(&abandoned),
    };
    if !pool.submit(job) {
        return reply(busy());
    }
    let patience = settings.server.queue.wait + settings.time + GRACE;
    match tokio::time::timeout(patience, receiver).await {
        Ok(Ok(response)) => reply(response),
        Ok(Err(_)) => reply(Response::text(500, "Internal Server Error\n")),
        Err(_) => {
            abandoned.store(true, Ordering::SeqCst);
            let message = format!(
                "{line} 500 {}ms: ran past its time limit and didn't stop; replacing its worker",
                arrived.elapsed().as_millis()
            );
            settings
                .log
                .write(&Entry::new(Level::Error, &message).reference(&reference));
            pool.replace_stuck();
            reply(Response::text(500, "Internal Server Error\n"))
        }
    }
}

fn reply(response: Response) -> hyper::Response<Full<Bytes>> {
    let mut builder = hyper::Response::builder().status(response.status);
    for (name, value) in &response.headers {
        builder = builder.header(name, value);
    }
    builder
        .body(Full::new(Bytes::from(response.body)))
        .unwrap_or_else(|_| {
            let mut fallback =
                hyper::Response::new(Full::new(Bytes::from_static(b"Internal Server Error\n")));
            *fallback.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
            fallback
        })
}
