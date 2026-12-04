//! Interim (1xx) responses, which hyper's server cannot send itself.
//!
//! hyper answers each request with exactly one response and turns a 1xx from
//! a handler into a 500 (`proto/h1/role.rs`). The one interim response it
//! writes, `100 Continue`, it writes by putting those bytes in its output
//! ahead of the final head (`proto/h1/conn.rs`). This does the same one layer
//! down: every connection is an [`InterimStream`], which queues what hyper
//! writes, and a handler can put a complete interim head into that queue
//! through the connection's [`Interim`] handle (in [`Peer`]).
//!
//! It is sound because:
//! - each `poll_write` is accepted whole, so the queue always ends where one
//!   of hyper's writes ended, never inside a head;
//! - while a handler is running, hyper writes nothing for that exchange but
//!   a complete `100 Continue`, and an HTTP/1.1 connection does not start
//!   the next exchange before this one's response is written;
//! - a handler sends an interim head only before it returns its response.
//!
//! hyper flushes its connection on every turn of its loop (`dispatch.rs`
//! `poll_loop`), so a queued head goes out as soon as the connection's task
//! runs; [`Interim::send`] wakes it. The tests below check the bytes on the
//! wire, so a hyper release that writes differently fails them.

use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

/// Above this many queued bytes a write waits for the socket.
const QUEUE_LIMIT: usize = 256 * 1024;

/// A TCP listener whose connections can carry interim responses, and that
/// takes the listener it is handed when the server is told to listen
/// elsewhere: the one it had is closed then, and the connections it accepted
/// go on.
pub(crate) struct InterimListener {
    listener: TcpListener,
    next: mpsc::UnboundedReceiver<TcpListener>,
}

impl InterimListener {
    /// Listen with `listener`, until a listener is sent to the other half.
    pub(crate) fn new(listener: TcpListener) -> (Self, mpsc::UnboundedSender<TcpListener>) {
        let (send, next) = mpsc::unbounded_channel();
        (InterimListener { listener, next }, send)
    }
}

impl Listener for InterimListener {
    type Io = InterimStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            tokio::select! {
                // Both are cancel safe: neither loses what it was waiting for.
                Some(next) = self.next.recv() => self.listener = next,
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, addr)) => return (InterimStream::new(stream), addr),
                    // As axum's own listener: a connection that failed is
                    // skipped; anything else (out of descriptors) waits a moment.
                    Err(e) if is_connection_error(&e) => {}
                    Err(_) => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
                },
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.listener.local_addr()
    }
}

fn is_connection_error(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
    )
}

/// What a connection's handlers know about it: who is at the other end, and
/// the way to send them an interim response.
#[derive(Clone)]
pub(crate) struct Peer {
    pub(crate) addr: SocketAddr,
    pub(crate) interim: Interim,
}

impl Connected<IncomingStream<'_, InterimListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, InterimListener>) -> Self {
        Peer {
            addr: *stream.remote_addr(),
            interim: Interim(stream.io().shared.clone()),
        }
    }
}

#[derive(Default)]
struct Shared {
    /// Bytes accepted from hyper or from [`Interim::send`] that the socket
    /// has not taken yet, in the order they must go out.
    queue: Vec<u8>,
    /// The connection task's waker, from its latest poll.
    waker: Option<Waker>,
    /// hyper was told to wait (`poll_write` returned `Pending`), so it still
    /// holds bytes of its own that must go out before anything queued now.
    /// It is cleared when hyper next flushes: hyper flushes the stream only
    /// once its own buffer is empty.
    hyper_holds: bool,
}

/// One connection, as hyper sees it.
pub(crate) struct InterimStream {
    tcp: TcpStream,
    shared: Arc<Mutex<Shared>>,
}

impl InterimStream {
    fn new(tcp: TcpStream) -> Self {
        InterimStream {
            tcp,
            shared: Arc::default(),
        }
    }

    /// Write queued bytes until the queue is empty or the socket is full.
    fn drain(&mut self, shared: &mut Shared, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        while !shared.queue.is_empty() {
            match Pin::new(&mut self.tcp).poll_write(cx, &shared.queue) {
                Poll::Ready(Ok(0)) => return Poll::Ready(Err(io::ErrorKind::WriteZero.into())),
                Poll::Ready(Ok(n)) => {
                    shared.queue.drain(..n);
                }
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => return Poll::Pending,
            }
        }
        Poll::Ready(Ok(()))
    }
}

impl AsyncRead for InterimStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let shared = this.shared.clone();
        let mut shared = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.waker = Some(cx.waker().clone());
        // A queued interim head goes out before anything more is read.
        if let Poll::Ready(Err(e)) = this.drain(&mut shared, cx) {
            return Poll::Ready(Err(e));
        }
        drop(shared);
        Pin::new(&mut this.tcp).poll_read(cx, buf)
    }
}

impl AsyncWrite for InterimStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let this = &mut *self;
        let shared = this.shared.clone();
        let mut shared = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.waker = Some(cx.waker().clone());
        if !shared.queue.is_empty() {
            match this.drain(&mut shared, cx) {
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending if shared.queue.len() >= QUEUE_LIMIT => {
                    shared.hyper_holds = true;
                    return Poll::Pending;
                }
                _ => {}
            }
        }
        if shared.queue.is_empty() {
            // The common case: straight to the socket, and whatever it does
            // not take is queued, so the buffer is still accepted whole.
            match Pin::new(&mut this.tcp).poll_write(cx, buf) {
                Poll::Ready(Ok(n)) => shared.queue.extend_from_slice(&buf[n..]),
                Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
                Poll::Pending => shared.queue.extend_from_slice(buf),
            }
        } else {
            shared.queue.extend_from_slice(buf);
        }
        Poll::Ready(Ok(buf.len()))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = &mut *self;
        let shared = this.shared.clone();
        let mut shared = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        shared.waker = Some(cx.waker().clone());
        shared.hyper_holds = false;
        std::task::ready!(this.drain(&mut shared, cx))?;
        drop(shared);
        Pin::new(&mut this.tcp).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        std::task::ready!(self.as_mut().poll_flush(cx))?;
        Pin::new(&mut self.tcp).poll_shutdown(cx)
    }
}

/// Sends interim responses on one connection.
#[derive(Clone)]
pub(crate) struct Interim(Arc<Mutex<Shared>>);

impl Interim {
    /// Queue one interim response and wake the connection to write it.
    /// `Ok(false)`: not sent, because hyper still holds bytes of an earlier
    /// answer on this connection (a pipelined request behind a slow reader);
    /// queuing now could put the head inside that answer.
    ///
    /// Call it only from the handler of the request it answers, before that
    /// handler returns: afterwards the bytes could land inside the next
    /// exchange. `status` must be 1xx and not 101; names and values must not
    /// contain CR or LF.
    pub(crate) fn send(&self, status: u16, reason: &str, headers: &[(&str, &str)]) -> Result<bool, String> {
        if !(100..200).contains(&status) || status == 101 {
            return Err(format!("{status} is not an interim response"));
        }
        let clean = |s: &str| !s.bytes().any(|b| b == b'\r' || b == b'\n');
        if !clean(reason) || !headers.iter().all(|(n, v)| clean(n) && clean(v) && !n.is_empty()) {
            return Err("an interim response cannot carry CR or LF".into());
        }
        let mut head = format!("HTTP/1.1 {status} {reason}\r\n");
        for (name, value) in headers {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut shared = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if shared.hyper_holds {
            return Ok(false);
        }
        shared.queue.extend_from_slice(head.as_bytes());
        if let Some(waker) = &shared.waker {
            waker.wake_by_ref();
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::StatusCode;
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use futures_util::StreamExt;
    use std::io::{Read, Write};
    use std::time::Duration;

    const RESUMPTION: &str = "Upload Resumption Supported";

    async fn upload(ConnectInfo(peer): ConnectInfo<Peer>, body: Body) -> impl IntoResponse {
        peer.interim
            .send(104, RESUMPTION, &[("Location", "http://127.0.0.1/api/v1/uploads/abc")])
            .unwrap();
        let mut received = 0usize;
        let mut stream = body.into_data_stream();
        while let Some(chunk) = stream.next().await {
            received += chunk.unwrap().len();
        }
        (StatusCode::CREATED, [("Upload-Offset", received.to_string())], "done")
    }

    async fn early(ConnectInfo(peer): ConnectInfo<Peer>) -> impl IntoResponse {
        let _ = peer;
        (StatusCode::OK, [("Fotela-Outcome", "duplicate")], "already there")
    }

    fn app() -> Router {
        Router::new()
            .route("/up", post(upload))
            .route("/early", post(early))
            .route("/plain", get(|| async { "plain" }))
            .route("/big", get(|| async { vec![b'x'; 4 << 20] }))
    }

    /// A server on a port of its own, kept running while the guard lives.
    fn server(port: u16) -> (tokio::runtime::Runtime, SocketAddr) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_io()
            .enable_time()
            .build()
            .unwrap();
        let listener = runtime
            .block_on(TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))))
            .unwrap();
        let addr = listener.local_addr().unwrap();
        runtime.spawn(async move {
            axum::serve(
                InterimListener::new(listener).0,
                app().into_make_service_with_connect_info::<Peer>(),
            )
            .await
        });
        (runtime, addr)
    }

    /// One client connection that reads response heads as they arrive.
    struct Wire {
        tcp: std::net::TcpStream,
        bytes: Vec<u8>,
        at: usize,
    }

    fn connect(addr: SocketAddr) -> Wire {
        let tcp = std::net::TcpStream::connect(addr).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        Wire {
            tcp,
            bytes: Vec::new(),
            at: 0,
        }
    }

    impl Wire {
        fn send(&mut self, bytes: &[u8]) {
            self.tcp.write_all(bytes).unwrap();
        }

        /// The next complete head (and, for a final response, its body by
        /// `Content-Length`, which is skipped).
        fn head(&mut self) -> String {
            loop {
                if let Some(end) = find(&self.bytes[self.at..], b"\r\n\r\n") {
                    let head = String::from_utf8(self.bytes[self.at..self.at + end].to_vec()).unwrap();
                    self.at += end + 4;
                    let code: u16 = head[9..12].parse().unwrap();
                    if code >= 200 {
                        let len = head
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(|v| v.parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        while self.bytes.len() < self.at + len {
                            self.read_more();
                        }
                        self.at += len;
                    }
                    return head;
                }
                self.read_more();
            }
        }

        fn read_more(&mut self) {
            let mut buf = [0u8; 65536];
            let n = self.tcp.read(&mut buf).expect("the server answered in time");
            assert!(
                n > 0,
                "the server closed the connection; so far: {}",
                String::from_utf8_lossy(&self.bytes)
            );
            self.bytes.extend_from_slice(&buf[..n]);
        }
    }

    fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    }

    fn status(head: &str) -> &str {
        head.lines().next().unwrap()
    }

    fn request(head: &str) -> Vec<u8> {
        head.replace('\n', "\r\n").into_bytes()
    }

    #[test]
    fn an_upload_gets_one_resumption_response_before_its_final_answer() {
        let (_rt, addr) = server(0);
        let mut wire = connect(addr);
        let body = vec![7u8; 1 << 20];
        wire.send(&request(&format!(
            "POST /up HTTP/1.1\nHost: x\nContent-Length: {}\n\n",
            body.len()
        )));
        wire.send(&body);
        let interim = wire.head();
        assert_eq!(status(&interim), "HTTP/1.1 104 Upload Resumption Supported");
        assert!(interim.contains("Location: http://127.0.0.1/api/v1/uploads/abc"));
        let last = wire.head();
        assert_eq!(status(&last), "HTTP/1.1 201 Created");
        assert!(last.to_ascii_lowercase().contains("upload-offset: 1048576"));
    }

    #[test]
    fn the_resumption_response_arrives_while_the_body_is_still_being_sent() {
        let (_rt, addr) = server(0);
        let mut wire = connect(addr);
        let half = vec![1u8; 4 << 20];
        wire.send(&request(&format!(
            "POST /up HTTP/1.1\nHost: x\nContent-Length: {}\n\n",
            2 * half.len()
        )));
        wire.send(&half);
        // Nothing more is sent until the 104 has been read.
        assert_eq!(status(&wire.head()), "HTTP/1.1 104 Upload Resumption Supported");
        wire.send(&half);
        assert_eq!(status(&wire.head()), "HTTP/1.1 201 Created");
    }

    #[test]
    fn a_continue_and_a_resumption_response_both_arrive_whole_before_the_final_answer() {
        let (_rt, addr) = server(0);
        let mut wire = connect(addr);
        let body = vec![3u8; 256 * 1024];
        wire.send(&request(&format!(
            "POST /up HTTP/1.1\nHost: x\nExpect: 100-continue\nContent-Length: {}\n\n",
            body.len()
        )));
        // The client waits for an interim answer before it sends the body.
        let mut statuses = vec![status(&wire.head()).to_owned()];
        wire.send(&body);
        while statuses.len() < 3 {
            statuses.push(status(&wire.head()).to_owned());
        }
        assert!(statuses[..2].contains(&"HTTP/1.1 100 Continue".to_owned()), "{statuses:?}");
        assert!(
            statuses[..2].contains(&"HTTP/1.1 104 Upload Resumption Supported".to_owned()),
            "{statuses:?}"
        );
        assert_eq!(statuses[2], "HTTP/1.1 201 Created");
    }

    #[test]
    fn the_next_request_on_the_connection_gets_no_interim_response() {
        let (_rt, addr) = server(0);
        let mut wire = connect(addr);
        wire.send(&request("POST /up HTTP/1.1\nHost: x\nContent-Length: 3\n\nabc"));
        assert_eq!(status(&wire.head()), "HTTP/1.1 104 Upload Resumption Supported");
        assert_eq!(status(&wire.head()), "HTTP/1.1 201 Created");
        wire.send(&request("GET /plain HTTP/1.1\nHost: x\n\n"));
        assert_eq!(status(&wire.head()), "HTTP/1.1 200 OK");
    }

    #[test]
    fn a_request_that_is_not_an_upload_gets_no_interim_response() {
        let (_rt, addr) = server(0);
        let mut wire = connect(addr);
        wire.send(&request("GET /plain HTTP/1.1\nHost: x\n\n"));
        assert_eq!(status(&wire.head()), "HTTP/1.1 200 OK");
    }

    #[test]
    fn an_upload_pipelined_behind_a_large_answer_never_splits_it() {
        // The client sends a request for a large answer and an upload in one
        // go and reads nothing for a while, so the socket fills and hyper
        // still holds the end of the first answer when the upload's handler
        // runs. Whatever is sent, the first answer must arrive whole and the
        // upload's answers after it.
        for _ in 0..5 {
            let (_rt, addr) = server(0);
            let mut wire = connect(addr);
            let body = vec![9u8; 1024];
            let mut both = request("GET /big HTTP/1.1\nHost: x\n\n");
            both.extend(request(&format!(
                "POST /up HTTP/1.1\nHost: x\nContent-Length: {}\n\n",
                body.len()
            )));
            both.extend(&body);
            wire.send(&both);
            std::thread::sleep(Duration::from_millis(300));
            let first = wire.head();
            assert_eq!(status(&first), "HTTP/1.1 200 OK", "{first}");
            let mut next = status(&wire.head()).to_owned();
            if next == "HTTP/1.1 104 Upload Resumption Supported" {
                next = status(&wire.head()).to_owned();
            }
            assert_eq!(next, "HTTP/1.1 201 Created");
        }
    }

    #[test]
    fn an_interim_response_must_be_1xx_and_carry_no_line_breaks() {
        let interim = Interim(Arc::default());
        assert!(interim.send(200, "OK", &[]).is_err());
        assert!(interim.send(101, "Switching Protocols", &[]).is_err());
        assert!(interim.send(104, RESUMPTION, &[("Location", "a\r\nSet-Cookie: x")]).is_err());
        assert!(interim.send(104, RESUMPTION, &[("Location", "/u/1")]).is_ok());
    }

    #[test]
    fn no_interim_response_is_queued_while_hyper_still_holds_bytes() {
        let held = Interim(Arc::new(Mutex::new(Shared {
            hyper_holds: true,
            ..Shared::default()
        })));
        assert_eq!(held.send(104, RESUMPTION, &[("Location", "/u/1")]), Ok(false));
        assert!(held.0.lock().unwrap().queue.is_empty());
        let free = Interim(Arc::default());
        assert_eq!(free.send(104, RESUMPTION, &[("Location", "/u/1")]), Ok(true));
    }

    #[test]
    fn a_listener_handed_over_takes_the_new_connections_and_one_accepted_before_goes_on() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_io()
            .enable_time()
            .build()
            .unwrap();
        let bind = || {
            runtime
                .block_on(TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))))
                .unwrap()
        };
        let first = bind();
        let old = first.local_addr().unwrap();
        let (listener, hand) = InterimListener::new(first);
        runtime.spawn(async move { axum::serve(listener, app().into_make_service_with_connect_info::<Peer>()).await });
        let plain = request("GET /plain HTTP/1.1\nHost: x\n\n");
        let mut kept = connect(old);
        kept.send(&plain);
        assert_eq!(status(&kept.head()), "HTTP/1.1 200 OK");

        let second = bind();
        let new = second.local_addr().unwrap();
        hand.send(second).unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while std::net::TcpStream::connect(old).is_ok() {
            assert!(std::time::Instant::now() < end, "{old} still takes connections");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut fresh = connect(new);
        fresh.send(&plain);
        assert_eq!(status(&fresh.head()), "HTTP/1.1 200 OK");
        kept.send(&plain);
        assert_eq!(
            status(&kept.head()),
            "HTTP/1.1 200 OK",
            "a connection accepted before goes on"
        );
    }

    /// Not a test: serves `/up`, `/early` and `/plain` on the port in
    /// `FOTELA_INTERIM_PORT` for a minute, for trying a proxy by hand.
    #[test]
    #[ignore]
    fn serve_for_a_proxy_check() {
        let port = std::env::var("FOTELA_INTERIM_PORT").unwrap().parse().unwrap();
        let (_rt, addr) = server(port);
        eprintln!("serving on {addr}");
        std::thread::sleep(Duration::from_secs(60));
    }
}
