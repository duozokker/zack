//! Live hints over SSE and WebSocket. A hint only says "drain sync".
use crate::{
    App, AppRef, Problem,
    auth::{self, Caller, allowed_origin},
    text,
};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{
        FromRequestParts, Query, Request, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderValue, header},
    response::{IntoResponse, Response},
    routing,
};
use serde::Deserialize;
use std::{
    convert::Infallible,
    future::{Future, Ready, ready},
    iter,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::broadcast::{Receiver, error::RecvError},
    time::Instant,
};
use tower::{Service, discover::ServiceList, util::CallAll};
use zack_proto::{ErrorCode, Hint, Seq};

const KEEPALIVE: Duration = Duration::from_secs(20);

pub fn routes() -> Router<Arc<App>> {
    Router::new().route("/api/v1/stream", routing::get(stream))
}

pub(crate) enum Step {
    Change(Hint),
    KeepAlive,
    Closed,
}
/// The state of one listener. The database head is the source of truth, so a
/// dropped, repeated or foreign hint can at most cost one extra read.
pub(crate) struct Feed {
    app: Arc<App>,
    caller: Caller,
    hints: Receiver<Hint>,
    last: Option<(i64, i64)>,
    tick: Instant,
    changes: bool,
    stopping: Option<tokio::sync::watch::Receiver<bool>>,
    /// The head may have moved. Survives a dropped `next`, so no wake is lost.
    stale: bool,
}
impl Feed {
    /// Subscribes first. The head is read later, so nothing falls in between.
    pub fn new(app: Arc<App>, caller: Caller, since: Option<Seq>, changes: bool) -> Self {
        Self {
            hints: app.core.subscribe_hints(),
            stopping: app.config.stopping.clone(),
            last: since.map(|seq| (seq.get(), caller.epoch)),
            app,
            caller,
            tick: Instant::now() + KEEPALIVE,
            changes,
            stale: true,
        }
    }
    /// `None` when the head did not move for this listener.
    async fn moved(&mut self) -> Result<Option<Hint>, ErrorCode> {
        // Access is checked on every wake, not only on a timer. A revocation is itself
        // a change, so it closes the stream it concerns at once.
        let fresh = auth::recheck(&self.app, &self.caller).await?;
        if !self.changes {
            return Ok(None);
        }
        let head = (fresh.head, fresh.epoch);
        if self.last == Some(head) {
            return Ok(None);
        }
        self.last = Some(head);
        Ok(Some(Hint {
            through: Seq::new(head.0)?,
            epoch: Seq::new(head.1)?,
        }))
    }
    pub async fn next(&mut self) -> Step {
        loop {
            if self.stale {
                match self.moved().await {
                    Ok(hint) => {
                        self.stale = false;
                        if let Some(hint) = hint {
                            return Step::Change(hint);
                        }
                    }
                    Err(_) => return Step::Closed,
                }
            }
            let stopping = &mut self.stopping;
            let stop = async {
                let seen = match stopping {
                    Some(stop) => stop.wait_for(|stop| *stop).await.is_ok(),
                    None => false,
                };
                if !seen {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = stop => return Step::Closed,
                hint = self.hints.recv() => {
                    if matches!(hint, Err(RecvError::Closed)) {
                        return Step::Closed;
                    }
                    // Coalesce a burst into one read. Falling behind is harmless.
                    self.hints = self.hints.resubscribe();
                    self.stale = true;
                }
                _ = tokio::time::sleep_until(self.tick) => {
                    self.tick = Instant::now() + KEEPALIVE;
                    // The next turn checks access and the head. That also catches
                    // commits of another process, which send no hint.
                    self.stale = true;
                    return Step::KeepAlive;
                }
            }
        }
    }
}

type Turn = Pin<Box<dyn Future<Output = (Feed, Step)> + Send>>;
fn turn(mut feed: Feed) -> Turn {
    Box::pin(async move {
        let step = feed.next().await;
        (feed, step)
    })
}
/// Yields one SSE block per call. The feed is awaited in `poll_ready`, which
/// keeps `CallAll` from asking for the next block before this one is sent.
struct Blocks {
    turn: Option<Turn>,
    block: Option<Bytes>,
    open: Arc<AtomicBool>,
}
impl<T> Service<T> for Blocks {
    type Response = Bytes;
    type Error = Infallible;
    type Future = Ready<Result<Bytes, Infallible>>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        if self.block.is_none()
            && let Some(current) = &mut self.turn
        {
            let (feed, step) = std::task::ready!(current.as_mut().poll(cx));
            let last = matches!(step, Step::Closed);
            self.turn = None;
            self.block = Some(match step {
                Step::Change(hint) => sse_change(&hint).into(),
                Step::KeepAlive => Bytes::from_static(b": keepalive\n\n"),
                Step::Closed => Bytes::from_static(b": closed\n\n"),
            });
            if last {
                self.open.store(false, Relaxed);
            } else {
                self.turn = Some(turn(feed));
            }
        }
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, _: T) -> Self::Future {
        ready(Ok(self.block.take().unwrap_or_default()))
    }
}
fn sse_change(hint: &Hint) -> String {
    let data = serde_json::to_string(hint).expect("hint serialization");
    format!("event: change\nid: {}\ndata: {data}\n\n", hint.through)
}
pub(crate) fn sse(feed: Feed) -> Response {
    let open = Arc::new(AtomicBool::new(true));
    let gate = open.clone();
    let blocks = Blocks {
        turn: Some(turn(feed)),
        block: None,
        open,
    };
    // tower supplies the only nameable stream among the workspace dependencies:
    // one request per block until the feed closes.
    let requests = iter::from_fn(move || gate.load(Relaxed).then_some(Idle));
    let body = Body::from_stream(CallAll::new(blocks, ServiceList::new::<()>(requests)));
    Response::builder()
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-accel-buffering", "no")
        .body(body)
        .expect("static headers")
}
/// Placeholder that satisfies `ServiceList`. It is never called.
#[derive(Clone, Copy)]
struct Idle;
impl Service<()> for Idle {
    type Response = ();
    type Error = Infallible;
    type Future = Ready<Result<(), Infallible>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, (): ()) -> Self::Future {
        ready(Ok(()))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamQuery {
    since: Option<Seq>,
}
async fn stream(State(app): AppRef, request: Request) -> Result<Response, Problem> {
    let (mut parts, _) = request.into_parts();
    let caller = auth::authenticate(&app, &parts, &[]).await?;
    if !caller.reads() {
        return Err(ErrorCode::Forbidden.into());
    }
    let Query(query) =
        Query::<StreamQuery>::try_from_uri(&parts.uri).map_err(|_| ErrorCode::InvalidInput)?;
    let since = match text(&parts.headers, "last-event-id") {
        Some(id) => Some(id.trim().parse().map_err(|_| ErrorCode::InvalidInput)?),
        None => query.since,
    };
    if parts.headers.contains_key(header::UPGRADE) {
        // Browsers do not apply CORS to WebSockets, so the origin is checked here. A session
        // cookie had to name it already.
        if text(&parts.headers, "origin").is_some_and(|o| !allowed_origin(&app, o)) {
            return Err(ErrorCode::Forbidden.into());
        }
        let upgrade = WebSocketUpgrade::from_request_parts(&mut parts, &())
            .await
            .map_err(|_| {
                Problem::new(
                    ErrorCode::InvalidInput,
                    "This WebSocket handshake is incomplete.",
                )
            })?;
        let feed = Feed::new(app, caller, since, true);
        return Ok(upgrade
            .max_message_size(1024)
            .on_upgrade(|socket| push(socket, feed)));
    }
    let accept = text(&parts.headers, "accept").unwrap_or("*/*");
    if !["text/event-stream", "text/*", "*/*"]
        .iter()
        .any(|kind| accept.contains(kind))
    {
        let mut reply = Problem::new(
            ErrorCode::InvalidInput,
            "Accept text/event-stream or upgrade to a WebSocket.",
        )
        .into_response();
        reply.headers_mut().insert(
            header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        return Ok(reply);
    }
    Ok(sse(Feed::new(app, caller, since, true)))
}
async fn push(mut socket: WebSocket, mut feed: Feed) {
    loop {
        // `next` is safe to drop: it stores no half-finished state.
        let message = tokio::select! {
            step = feed.next() => match step {
                Step::Change(hint) => Message::Text(serde_json::to_string(&hint).expect("hint serialization").into()),
                Step::KeepAlive => Message::Ping(Bytes::new()),
                Step::Closed => {
                    let _ = socket.send(Message::Close(None)).await;
                    return;
                }
            },
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => continue,
            },
        };
        let sent = tokio::time::timeout(Duration::from_secs(10), socket.send(message));
        if !matches!(sent.await, Ok(Ok(()))) {
            return;
        }
    }
}
