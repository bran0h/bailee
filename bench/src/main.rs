//! Load generator for mail catchers. Sends messages over SMTP from many
//! concurrent connections, then measures HTTP API latency. Talks raw SMTP and
//! HTTP/1.1 so the client stays cheap and identical for every server.
//!
//!   bailee-bench --smtp host:1025 --http host:8025 [--messages 20000]
//!                [--connections 50] [--size 6000] [--requests 300]
//!
//! The API calls use MailHog's v2 endpoints, which bailee also serves, so both
//! servers do the same work.

use std::{
    env,
    time::{Duration, Instant},
};

use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

struct Args {
    smtp: String,
    http: String,
    messages: usize,
    connections: usize,
    size: usize,
    requests: usize,
}

fn args() -> Args {
    let mut a = Args {
        smtp: "127.0.0.1:1025".into(),
        http: "127.0.0.1:8025".into(),
        messages: 20_000,
        connections: 50,
        size: 6_000,
        requests: 300,
    };
    let mut it = env::args().skip(1);
    while let Some(k) = it.next() {
        let v = it.next().unwrap_or_else(|| panic!("missing value for {k}"));
        match k.as_str() {
            "--smtp" => a.smtp = v,
            "--http" => a.http = v,
            "--messages" => a.messages = v.parse().expect("--messages"),
            "--connections" => a.connections = v.parse().expect("--connections"),
            "--size" => a.size = v.parse().expect("--size"),
            "--requests" => a.requests = v.parse().expect("--requests"),
            _ => panic!("unknown flag {k}"),
        }
    }
    a
}

/// A multipart/alternative newsletter-like message of roughly `size` bytes.
fn message(n: usize, size: usize) -> String {
    let filler = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ";
    let para = filler.repeat((size / 2 / filler.len()).max(1));
    format!(
        "From: Acme <news@acme.test>\r\nTo: user{u}@example.test\r\nSubject: Weekly update #{n}\r\n\
         Date: Wed, 16 Dec 2026 10:00:00 +0000\r\nMessage-ID: <{n}@acme.test>\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
         {para}\r\nRead more: https://acme.test/posts/{n}\r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
         <html><body><h1>Weekly update #{n}</h1><p>{para}</p><a href=\"https://acme.test/posts/{n}\">Read more</a></body></html>\r\n--b--\r\n",
        u = n % 100,
    )
}

async fn expect(rd: &mut BufReader<tokio::net::tcp::OwnedReadHalf>, code: &str) {
    let mut line = String::new();
    loop {
        line.clear();
        if rd.read_line(&mut line).await.expect("read") == 0 {
            panic!("connection closed, expected {code}");
        }
        assert!(line.starts_with(code), "expected {code}, got {line:?}");
        if line.as_bytes().get(3) != Some(&b'-') {
            return;
        }
    }
}

/// Send `count` messages over one connection; returns per-message latencies.
async fn sender(addr: String, first: usize, count: usize, size: usize) -> Vec<Duration> {
    let sock = TcpStream::connect(&addr).await.expect("connect smtp");
    sock.set_nodelay(true).ok();
    let (rd, mut wr) = sock.into_split();
    let mut rd = BufReader::new(rd);
    expect(&mut rd, "220").await;
    wr.write_all(b"EHLO bench\r\n").await.unwrap();
    expect(&mut rd, "250").await;
    let mut lat = Vec::with_capacity(count);
    for n in first..first + count {
        let t = Instant::now();
        let to = format!("user{}@example.test", n % 100);
        wr.write_all(b"MAIL FROM:<news@acme.test>\r\n")
            .await
            .unwrap();
        expect(&mut rd, "250").await;
        wr.write_all(format!("RCPT TO:<{to}>\r\n").as_bytes())
            .await
            .unwrap();
        expect(&mut rd, "250").await;
        wr.write_all(b"DATA\r\n").await.unwrap();
        expect(&mut rd, "354").await;
        wr.write_all(message(n, size).as_bytes()).await.unwrap();
        wr.write_all(b".\r\n").await.unwrap();
        expect(&mut rd, "250").await;
        lat.push(t.elapsed());
    }
    wr.write_all(b"QUIT\r\n").await.ok();
    lat
}

async fn http_get(addr: &str, path: &str) -> (u16, usize) {
    let mut sock = TcpStream::connect(addr).await.expect("connect http");
    sock.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: bench\r\nConnection: close\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut buf = Vec::new();
    sock.read_to_end(&mut buf).await.unwrap();
    let status = std::str::from_utf8(&buf[9..12])
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    (status, buf.len())
}

fn pct(sorted: &[Duration], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i].as_secs_f64() * 1000.0
}

/// Prints a human-readable line and returns (p50, p99) in ms.
async fn api(name: &str, addr: &str, path: &str, n: usize) -> (f64, f64) {
    let mut lat = Vec::with_capacity(n);
    let mut bytes = 0;
    for _ in 0..n {
        let t = Instant::now();
        let (status, len) = http_get(addr, path).await;
        assert_eq!(status, 200, "{path} returned {status}");
        lat.push(t.elapsed());
        bytes = len;
    }
    lat.sort();
    println!(
        "api {name:<8} p50 {:>8.2} ms  p99 {:>8.2} ms  ({} KB)",
        pct(&lat, 0.5),
        pct(&lat, 0.99),
        bytes / 1024
    );
    (pct(&lat, 0.5), pct(&lat, 0.99))
}

#[tokio::main]
async fn main() {
    let a = args();
    let per = a.messages / a.connections;
    let start = Instant::now();
    let tasks: Vec<_> = (0..a.connections)
        .map(|c| tokio::spawn(sender(a.smtp.clone(), c * per, per, a.size)))
        .collect();
    let mut lat = Vec::new();
    for t in tasks {
        lat.extend(t.await.unwrap());
    }
    let secs = start.elapsed().as_secs_f64();
    lat.sort();
    println!(
        "smtp     {} messages of ~{} KB over {} connections in {:.2} s: {:.0} msg/s  p50 {:.2} ms  p99 {:.2} ms",
        lat.len(),
        a.size / 1024,
        a.connections,
        secs,
        lat.len() as f64 / secs,
        pct(&lat, 0.5),
        pct(&lat, 0.99)
    );
    let rate = lat.len() as f64 / secs;
    let (smtp50, smtp99) = (pct(&lat, 0.5), pct(&lat, 0.99));
    let list = api(
        "list",
        &a.http,
        "/api/v2/messages?start=0&limit=50",
        a.requests,
    )
    .await;
    let search = api(
        "search",
        &a.http,
        "/api/v2/search?kind=to&query=user42%40example.test&start=0&limit=50",
        a.requests / 3,
    )
    .await;
    // One machine-readable line for scripts.
    println!(
        "RESULT smtp_rate={rate:.0} smtp_p50={smtp50:.2} smtp_p99={smtp99:.2} list_p50={:.2} list_p99={:.2} search_p50={:.2} search_p99={:.2}",
        list.0, list.1, search.0, search.1
    );
}
