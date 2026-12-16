//! A small, permissive SMTP server (RFC 5321 subset) that accepts everything
//! and hands each message to the store. Any AUTH succeeds. TLS is optional:
//! STARTTLS on the plain port and/or a separate implicit-TLS port.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use bytes::{Bytes, BytesMut};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::timeout,
};
use tracing::{debug, info, warn};

use tokio_rustls::TlsAcceptor;

use crate::{
    metrics,
    store::{Envelope, Store},
};

const MAX_LINE: usize = 4096;
const IDLE_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_RECIPIENTS: usize = 1000;
const TLS_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Config {
    pub hostname: String,
    pub max_size: usize,
    /// Offer STARTTLS on the plain port.
    pub starttls: Option<TlsAcceptor>,
    /// Refuse AUTH, MAIL and RCPT until the connection is encrypted.
    pub require_tls: bool,
}

/// Plain listener: clients connect unencrypted and may upgrade with STARTTLS.
/// With `implicit_tls`, every connection starts with a TLS handshake (SMTPS).
pub async fn serve(
    listener: TcpListener,
    store: Arc<Store>,
    cfg: Arc<Config>,
    implicit_tls: Option<TlsAcceptor>,
) {
    loop {
        match listener.accept().await {
            Ok((sock, peer)) => {
                let _ = sock.set_nodelay(true);
                metrics::SMTP_SESSIONS.inc();
                let store = store.clone();
                let cfg = cfg.clone();
                let implicit = implicit_tls.clone();
                tokio::spawn(async move {
                    let result = match implicit {
                        Some(acceptor) => match timeout(TLS_TIMEOUT, acceptor.accept(sock)).await {
                            Ok(Ok(tls)) => {
                                session(tls, peer, &store, &cfg, true, true).await.map(drop)
                            }
                            Ok(Err(e)) => Err(e),
                            Err(_) => Err(std::io::Error::other("TLS handshake timed out")),
                        },
                        None => handle_plain(sock, peer, &store, &cfg).await,
                    };
                    if let Err(e) = result {
                        debug!(%peer, "smtp session ended: {e}");
                    }
                });
            }
            Err(e) => {
                warn!("smtp accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

enum Line {
    Data(Vec<u8>),
    TooLong,
    Eof,
}

/// Read one line (including the terminator), refusing to buffer more than `max` bytes.
async fn read_line<R: AsyncRead + Unpin>(
    r: &mut BufReader<R>,
    buf: &mut Vec<u8>,
    max: usize,
) -> std::io::Result<Line> {
    buf.clear();
    let mut too_long = false;
    loop {
        let available = timeout(IDLE_TIMEOUT, r.fill_buf())
            .await
            .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "idle timeout"))??;
        if available.is_empty() {
            return Ok(if buf.is_empty() && !too_long {
                Line::Eof
            } else if too_long {
                Line::TooLong
            } else {
                Line::Data(std::mem::take(buf))
            });
        }
        let (chunk, done) = match memchr(b'\n', available) {
            Some(i) => (&available[..=i], true),
            None => (available, false),
        };
        let n = chunk.len();
        if !too_long {
            if buf.len() + n > max {
                too_long = true;
                buf.clear();
            } else {
                buf.extend_from_slice(chunk);
            }
        }
        r.consume(n);
        if done {
            return Ok(if too_long {
                Line::TooLong
            } else {
                Line::Data(std::mem::take(buf))
            });
        }
    }
}

fn memchr(needle: u8, hay: &[u8]) -> Option<usize> {
    hay.iter().position(|&b| b == needle)
}

/// Extract the address from `FROM:<a@b> SIZE=..` / `TO:<a@b>`.
fn parse_path(arg: &str) -> Option<String> {
    let colon = arg.find(':')?;
    let rest = arg[colon + 1..].trim_start();
    if let Some(stripped) = rest.strip_prefix('<') {
        let end = stripped.find('>')?;
        Some(stripped[..end].to_owned())
    } else {
        rest.split_whitespace().next().map(str::to_owned)
    }
}

async fn handle_plain(
    sock: tokio::net::TcpStream,
    peer: SocketAddr,
    store: &Store,
    cfg: &Config,
) -> std::io::Result<()> {
    let Some(sock) = session(sock, peer, store, cfg, false, true).await? else {
        return Ok(());
    };
    // The client asked for STARTTLS and got 220: switch to TLS and start over.
    let acceptor = cfg
        .starttls
        .clone()
        .expect("STARTTLS only offered with TLS");
    let tls = timeout(TLS_TIMEOUT, acceptor.accept(sock))
        .await
        .map_err(|_| std::io::Error::other("TLS handshake timed out"))??;
    session(tls, peer, store, cfg, true, false).await.map(drop)
}

/// Run one SMTP conversation. Returns the stream when the client issued
/// STARTTLS, so the caller can upgrade it and run a new session over TLS.
async fn session<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    peer: SocketAddr,
    store: &Store,
    cfg: &Config,
    tls: bool,
    greet: bool,
) -> std::io::Result<Option<S>> {
    let mut rd = BufReader::with_capacity(64 * 1024, stream);
    let host = &cfg.hostname;
    let offer_starttls = !tls && cfg.starttls.is_some();
    let need_tls = cfg.require_tls && !tls;

    // After STARTTLS the client sends EHLO again without waiting for a banner.
    if greet {
        rd.get_mut()
            .write_all(format!("220 {host} ESMTP bailee ready\r\n").as_bytes())
            .await?;
    }

    let mut helo = String::new();
    let mut from: Option<String> = None;
    let mut rcpts: Vec<String> = Vec::new();
    let mut line = Vec::with_capacity(512);

    loop {
        let raw = match read_line(&mut rd, &mut line, MAX_LINE).await? {
            Line::Eof => return Ok(None),
            Line::TooLong => {
                rd.get_mut()
                    .write_all(b"500 5.5.2 Line too long\r\n")
                    .await?;
                continue;
            }
            Line::Data(d) => d,
        };
        let text = String::from_utf8_lossy(&raw);
        let text = text.trim_end_matches(['\r', '\n']);
        let (verb, arg) = match text.split_once(' ') {
            Some((v, a)) => (v, a.trim()),
            None => (text, ""),
        };

        match verb.to_ascii_uppercase().as_str() {
            "EHLO" => {
                helo = arg.to_owned();
                from = None;
                rcpts.clear();
                let reply = format!(
                    "250-{host} greets {arg}\r\n250-PIPELINING\r\n250-8BITMIME\r\n250-SMTPUTF8\r\n250-ENHANCEDSTATUSCODES\r\n250-SIZE {}\r\n{}250-AUTH PLAIN LOGIN CRAM-MD5\r\n250 HELP\r\n",
                    cfg.max_size,
                    if offer_starttls {
                        "250-STARTTLS\r\n"
                    } else {
                        ""
                    },
                );
                rd.get_mut().write_all(reply.as_bytes()).await?;
            }
            "HELO" => {
                helo = arg.to_owned();
                from = None;
                rcpts.clear();
                rd.get_mut()
                    .write_all(format!("250 {host}\r\n").as_bytes())
                    .await?;
            }
            "AUTH" | "MAIL" | "RCPT" if need_tls => {
                rd.get_mut()
                    .write_all(b"530 5.7.0 Must issue a STARTTLS command first\r\n")
                    .await?;
            }
            "AUTH" => {
                let mut parts = arg.split_whitespace();
                let mech = parts.next().unwrap_or_default().to_ascii_uppercase();
                let initial = parts.next();
                let ok = match mech.as_str() {
                    "PLAIN" => {
                        if initial.is_none() {
                            rd.get_mut().write_all(b"334 \r\n").await?;
                            if matches!(read_line(&mut rd, &mut line, MAX_LINE).await?, Line::Eof) {
                                return Ok(None);
                            }
                        }
                        true
                    }
                    "LOGIN" => {
                        if initial.is_none() {
                            rd.get_mut().write_all(b"334 VXNlcm5hbWU6\r\n").await?;
                            if matches!(read_line(&mut rd, &mut line, MAX_LINE).await?, Line::Eof) {
                                return Ok(None);
                            }
                        }
                        rd.get_mut().write_all(b"334 UGFzc3dvcmQ6\r\n").await?;
                        if matches!(read_line(&mut rd, &mut line, MAX_LINE).await?, Line::Eof) {
                            return Ok(None);
                        }
                        true
                    }
                    "CRAM-MD5" => {
                        // base64("<bailee@localhost>")
                        rd.get_mut()
                            .write_all(b"334 PGJhaWxlZUBsb2NhbGhvc3Q+\r\n")
                            .await?;
                        if matches!(read_line(&mut rd, &mut line, MAX_LINE).await?, Line::Eof) {
                            return Ok(None);
                        }
                        true
                    }
                    _ => false,
                };
                if ok {
                    rd.get_mut()
                        .write_all(b"235 2.7.0 Authentication successful\r\n")
                        .await?;
                } else {
                    rd.get_mut()
                        .write_all(b"504 5.5.4 Unrecognized authentication type\r\n")
                        .await?;
                }
            }
            "MAIL" => match parse_path(arg) {
                Some(addr) => {
                    from = Some(addr);
                    rcpts.clear();
                    rd.get_mut().write_all(b"250 2.1.0 Ok\r\n").await?;
                }
                None => {
                    rd.get_mut()
                        .write_all(b"501 5.5.4 Syntax: MAIL FROM:<address>\r\n")
                        .await?
                }
            },
            "RCPT" => {
                if from.is_none() {
                    rd.get_mut()
                        .write_all(b"503 5.5.1 Need MAIL command\r\n")
                        .await?;
                } else if rcpts.len() >= MAX_RECIPIENTS {
                    rd.get_mut()
                        .write_all(b"452 4.5.3 Too many recipients\r\n")
                        .await?;
                } else {
                    match parse_path(arg) {
                        Some(addr) => {
                            rcpts.push(addr);
                            rd.get_mut().write_all(b"250 2.1.5 Ok\r\n").await?;
                        }
                        None => {
                            rd.get_mut()
                                .write_all(b"501 5.5.4 Syntax: RCPT TO:<address>\r\n")
                                .await?
                        }
                    }
                }
            }
            "DATA" => {
                if from.is_none() || rcpts.is_empty() {
                    rd.get_mut()
                        .write_all(b"503 5.5.1 Need RCPT command\r\n")
                        .await?;
                    continue;
                }
                rd.get_mut()
                    .write_all(b"354 End data with <CR><LF>.<CR><LF>\r\n")
                    .await?;
                match read_data(&mut rd, &mut line, cfg.max_size).await? {
                    None => return Ok(None),
                    Some(Err(())) => {
                        metrics::REJECTED.inc();
                        rd.get_mut()
                            .write_all(b"552 5.3.4 Message too big\r\n")
                            .await?;
                    }
                    Some(Ok(data)) => {
                        let env_from = from.take().unwrap_or_default();
                        let env_to = std::mem::take(&mut rcpts);
                        let size = data.len();
                        metrics::RECEIVED.inc();
                        metrics::RECEIVED_BYTES.add(size as u64);
                        let env = Envelope {
                            from: env_from.clone(),
                            to: env_to,
                            helo: helo.clone(),
                        };
                        let id = store.insert(env, data);
                        info!(%peer, %id, from = %env_from, size, tls, "message received");
                        rd.get_mut()
                            .write_all(format!("250 2.0.0 Ok: queued as {id}\r\n").as_bytes())
                            .await?;
                    }
                }
                from = None;
                rcpts.clear();
            }
            "RSET" => {
                from = None;
                rcpts.clear();
                rd.get_mut().write_all(b"250 2.0.0 Ok\r\n").await?;
            }
            "NOOP" => rd.get_mut().write_all(b"250 2.0.0 Ok\r\n").await?,
            "VRFY" => {
                rd.get_mut()
                    .write_all(b"252 2.1.5 Cannot VRFY user, but will accept message\r\n")
                    .await?
            }
            "HELP" => {
                rd.get_mut()
                    .write_all(b"214 2.0.0 bailee: a fake SMTP server for development\r\n")
                    .await?
            }
            "STARTTLS" if offer_starttls => {
                if !rd.buffer().is_empty() {
                    // Commands pipelined after STARTTLS could be injected in
                    // plaintext (CVE-2011-0411 style); refuse the session.
                    rd.get_mut()
                        .write_all(b"501 5.5.1 No commands may follow STARTTLS\r\n")
                        .await?;
                    return Ok(None);
                }
                rd.get_mut()
                    .write_all(b"220 2.0.0 Ready to start TLS\r\n")
                    .await?;
                return Ok(Some(rd.into_inner()));
            }
            "STARTTLS" if tls => {
                rd.get_mut()
                    .write_all(b"503 5.5.1 TLS already active\r\n")
                    .await?
            }
            "STARTTLS" => {
                rd.get_mut()
                    .write_all(b"454 4.7.0 TLS not available\r\n")
                    .await?
            }
            "QUIT" => {
                rd.get_mut().write_all(b"221 2.0.0 Bye\r\n").await?;
                rd.get_mut().shutdown().await.ok();
                return Ok(None);
            }
            "" => {}
            _ => {
                rd.get_mut()
                    .write_all(b"502 5.5.2 Command not recognized\r\n")
                    .await?
            }
        }
    }
}

/// Read DATA until a lone ".". Returns None on EOF, Some(Err) if the size limit was hit.
async fn read_data<R: AsyncRead + Unpin>(
    rd: &mut BufReader<R>,
    line: &mut Vec<u8>,
    max_size: usize,
) -> std::io::Result<Option<Result<Bytes, ()>>> {
    let mut data = BytesMut::with_capacity(16 * 1024);
    let mut too_big = false;
    loop {
        // Body lines may legally be up to 1000 bytes, but be lenient.
        let raw = match read_line(rd, line, 1024 * 1024).await? {
            Line::Eof => return Ok(None),
            Line::TooLong => {
                too_big = true;
                continue;
            }
            Line::Data(d) => d,
        };
        if raw == b".\r\n" || raw == b".\n" || raw == b"." {
            break;
        }
        if too_big {
            continue;
        }
        let content: &[u8] = if raw.first() == Some(&b'.') {
            &raw[1..]
        } else {
            &raw
        };
        if data.len() + content.len() > max_size {
            too_big = true;
            data.clear();
            continue;
        }
        // Normalize bare LF to CRLF so the stored message is canonical.
        if content.ends_with(b"\r\n") {
            data.extend_from_slice(content);
        } else if let Some(stripped) = content.strip_suffix(b"\n") {
            data.extend_from_slice(stripped);
            data.extend_from_slice(b"\r\n");
        } else {
            data.extend_from_slice(content);
        }
    }
    if too_big {
        return Ok(Some(Err(())));
    }
    // The buffer grows in steps (16 KB to start), and a stored message keeps
    // its whole allocation; copy it to an exact-size one when the slack is large.
    let data = if data.capacity() - data.len() > 1024 {
        Bytes::copy_from_slice(&data)
    } else {
        data.freeze()
    };
    Ok(Some(Ok(data)))
}
