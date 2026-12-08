//! Bandwidth: the bytes the server itself receives and sends over HTTP, counted as request
//! and response bodies flow through [`count`]. Network interface counters would also count
//! everything else on the machine (or the container's other traffic), so they aren't used.

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use http_body::{Frame, SizeHint};

/// Running totals of body bytes, since the server started. Cheap to clone and to update:
/// two atomic counters, no lock.
#[derive(Debug, Clone, Default)]
pub struct ByteCounters(Arc<Totals>);

#[derive(Debug, Default)]
struct Totals {
    received: AtomicU64,
    sent: AtomicU64,
}

impl ByteCounters {
    /// Body bytes received so far.
    pub fn received(&self) -> u64 {
        self.0.received.load(Ordering::Relaxed)
    }

    /// Body bytes sent so far.
    pub fn sent(&self) -> u64 {
        self.0.sent.load(Ordering::Relaxed)
    }

    fn add(&self, direction: Direction, bytes: usize) {
        let counter = match direction {
            Direction::Received => &self.0.received,
            Direction::Sent => &self.0.sent,
        };
        counter.fetch_add(bytes as u64, Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy)]
enum Direction {
    Received,
    Sent,
}

/// Middleware (`axum::middleware::from_fn_with_state`) that counts every request and
/// response body into `counters` as it flows. Put it outside compression, so what is counted
/// is what goes over the network. Nothing is buffered: a stream is counted frame by frame.
pub async fn count(State(counters): State<ByteCounters>, request: Request, next: Next) -> Response {
    let received = counters.clone();
    let request = request.map(|body| Counted::wrap(body, received, Direction::Received));
    next.run(request)
        .await
        .map(|body| Counted::wrap(body, counters, Direction::Sent))
}

/// A body that adds the size of each data frame to a counter as it passes.
struct Counted {
    inner: Body,
    counters: ByteCounters,
    direction: Direction,
}

impl Counted {
    fn wrap(inner: Body, counters: ByteCounters, direction: Direction) -> Body {
        Body::new(Self {
            inner,
            counters,
            direction,
        })
    }
}

impl http_body::Body for Counted {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = &mut *self;
        let polled = Pin::new(&mut this.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(data) = frame.data_ref()
        {
            this.counters.add(this.direction, data.len());
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::http::StatusCode;
    use axum::routing::{get, post};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn app(counters: &ByteCounters) -> Router {
        Router::new()
            .route("/fixed", get(|| async { "x".repeat(1000) }))
            .route(
                "/stream",
                get(|| async {
                    let chunks =
                        (0..5).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![0u8; 300])));
                    Body::from_stream(futures::stream::iter(chunks))
                }),
            )
            .route(
                "/upload",
                post(|body: Bytes| async move { body.len().to_string() }),
            )
            .layer(axum::middleware::from_fn_with_state(
                counters.clone(),
                count,
            ))
    }

    #[tokio::test]
    async fn bodies_are_counted_as_they_flow() {
        let counters = ByteCounters::default();
        let app = app(&counters);

        let response = app
            .clone()
            .oneshot(Request::get("/fixed").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        // Nothing is counted before the body is read, and the length is still known.
        assert_eq!(counters.sent(), 0);
        assert_eq!(
            http_body::Body::size_hint(response.body()).exact(),
            Some(1000)
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.len(), 1000);
        assert_eq!(counters.sent(), 1000);

        let response = app
            .clone()
            .oneshot(
                Request::post("/upload")
                    .body(Body::from(vec![1u8; 4096]))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&body[..], b"4096");
        assert_eq!(counters.received(), 4096);
        assert_eq!(counters.sent(), 1004);

        // A stream is counted frame by frame.
        let response = app
            .oneshot(Request::get("/stream").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let mut body = response.into_body();
        let first = body.frame().await.unwrap().unwrap();
        assert_eq!(first.data_ref().map(Bytes::len), Some(300));
        assert_eq!(
            counters.sent(),
            1304,
            "the first frame is counted on its own"
        );
        while body.frame().await.is_some() {}
        assert_eq!(counters.sent(), 1004 + 1500);
    }
}
