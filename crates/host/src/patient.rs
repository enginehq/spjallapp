//! What waits for somebody only for so long.

use std::io::{self, IoSlice};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, ready};
use std::time::{Duration, Instant};

use axum::BoxError;
use axum::body::{Body, Bytes, HttpBody};
use hyper::body::{Frame, SizeHint};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::Sleep;

use crate::places::Place;

/// A connection that has a place for as long as it is there, whatever becomes of it.
pub struct Line<S> {
    pub line: S,
    pub _place: Place,
}

impl<S: AsyncRead + Unpin> AsyncRead for Line<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        into: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.line).poll_read(cx, into)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Line<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.line).poll_write(cx, data)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.line).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.line).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.line).poll_write_vectored(cx, data)
    }

    fn is_write_vectored(&self) -> bool {
        self.line.is_write_vectored()
    }
}

/// What is sent through here, which ends with an error when nothing more comes of it for a while. It is
/// only waited for when it can be passed on.
pub struct Sent {
    body: Body,
    patience: Duration,
    waits: Option<Pin<Box<Sleep>>>,
    _place: Option<Place>,
}

impl Sent {
    pub fn new(body: Body, patience: Duration, place: Option<Place>) -> Self {
        Self { body, patience, waits: None, _place: place }
    }
}

impl HttpBody for Sent {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, BoxError>>> {
        if let Poll::Ready(frame) = Pin::new(&mut self.body).poll_frame(cx) {
            self.waits = None;
            return Poll::Ready(frame.map(|frame| frame.map_err(Into::into)));
        }
        let patience = self.patience;
        let waits = self.waits.get_or_insert_with(|| Box::pin(tokio::time::sleep(patience)));
        ready!(waits.as_mut().poll(cx));
        Poll::Ready(Some(Err("nothing more came".into())))
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

/// When somebody last wanted something.
pub struct Busy(Mutex<(usize, Instant)>);

/// Something that somebody wants, until this is dropped.
pub struct Wants(Arc<Busy>);

impl Busy {
    pub fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new((0, Instant::now()))))
    }

    pub fn wants(self: &Arc<Self>) -> Wants {
        self.0.lock().unwrap().0 += 1;
        Wants(self.clone())
    }

    /// Returns when they wanted nothing for so long.
    pub async fn over(&self, quiet: Duration) {
        loop {
            let (now, last) = *self.0.lock().unwrap();
            let since = if now > 0 { Duration::ZERO } else { last.elapsed() };
            if since >= quiet {
                return;
            }
            tokio::time::sleep(quiet - since).await;
        }
    }
}

impl Drop for Wants {
    fn drop(&mut self) {
        let mut busy = self.0.0.lock().unwrap();
        *busy = (busy.0 - 1, Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn what_stops_coming_ends() {
        let whole = Sent::new(Body::from("hello"), Duration::from_millis(50), None);
        assert_eq!(whole.size_hint().exact(), Some(5));
        assert_eq!(axum::body::to_bytes(Body::new(whole), 9).await.unwrap(), "hello");
        let (mut to, from) = tokio::io::duplex(64);
        tokio::io::AsyncWriteExt::write_all(&mut to, b"hel").await.unwrap();
        let from = futures_util::stream::unfold(from, async |mut from| {
            let mut some = [0; 8];
            let length = tokio::io::AsyncReadExt::read(&mut from, &mut some).await.ok()?;
            Some((Ok::<_, io::Error>(some[..length].to_vec()), from))
        });
        let cut = Sent::new(Body::from_stream(from), Duration::from_millis(50), None);
        assert!(axum::body::to_bytes(Body::new(cut), 9).await.is_err());
    }

    #[tokio::test]
    async fn quiet_is_when_nothing_is_wanted() {
        let (busy, quiet) = (Busy::new(), Duration::from_millis(40));
        let wants = busy.wants();
        assert!(tokio::time::timeout(quiet * 4, busy.over(quiet)).await.is_err());
        drop(wants);
        tokio::time::timeout(quiet * 20, busy.over(quiet)).await.unwrap();
    }
}
