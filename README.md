# bailee

[![CI](https://github.com/bran0h/bailee/actions/workflows/ci.yml/badge.svg)](https://github.com/bran0h/bailee/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast mail catcher for development. Point your app's SMTP at bailee and every email it sends shows up in a modern web UI, and in an API your tests can use, instead of reaching real inboxes.

It's a single ~9 MB static binary (Rust, with the Nuxt UI embedded). It's also a drop-in replacement for MailHog: the MailHog v1/v2 API is supported, so existing test suites keep working, and it [accepts mail about 10× faster with a third of the memory](#benchmark).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/screenshot-dark.png">
  <img alt="bailee web UI: message list grouped by project and recipient, with an HTML email preview" src="docs/images/screenshot-light.png">
</picture>

## Features

- **Catches everything.** An SMTP server accepts any sender, recipient and `AUTH` credentials.
- **Live web UI.** New mail appears instantly. Search, unread tracking, multi-select, keyboard shortcuts, light and dark themes, desktop notifications.
- **Realistic preview.** HTML in a sandboxed iframe (scripts blocked) at desktop, tablet and phone widths, plus a simulated dark mode. Also text, headers and source views, inline `cid:` images, attachments, `.eml` export, and opening attached emails.
- **Deliverability.** DKIM signature verification and a SpamAssassin-style spam score with the rules that matched.
- **Email checks.** Subject length, missing headers, plain-text alternative, one-click unsubscribe, Gmail's 102 KB clipping limit, images without alt, client compatibility hints (via [caniemail.com](https://www.caniemail.com)), and a broken link and image checker.
- **Built for tests.** Wait for the next matching email instead of polling, and pull out links and verification codes in one call.
- **MCP server.** AI agents (Claude Code, Cursor, …) can read, wait for and act on caught mail through `/mcp`.
- **Mailboxes.** Group mail by recipient or by an `X-Bailee-Project` header.
- **Release.** Forward a caught message to a real SMTP server to check it in a real inbox.
- **Optional persistence.** Store messages on disk (`--storage`), one `.eml` plus a `.json` sidecar each.
- **Webhooks.** Post new mail to Slack, Discord or any URL, optionally signed.
- **TLS.** Optional STARTTLS and SMTPS, with your certificate or a generated one.
- **Operations.** Prometheus `/metrics`, `/healthz`, basic auth, automatic cleanup by age, and a [Helm chart](#kubernetes) for shared staging instances.

## Install

**Homebrew** (macOS and Linux)

```sh
brew tap bran0h/tap
brew trust bran0h/tap             # Homebrew asks you to trust third-party taps
brew install bailee
brew services start bailee        # optional: run in the background
```

**Docker**

```sh
docker run --rm -p 1025:1025 -p 8025:8025 ghcr.io/bran0h/bailee
```

**Kubernetes**: see [below](#kubernetes).

**Binaries** for Linux (static), macOS and Windows are on the [releases page](https://github.com/bran0h/bailee/releases).

**From source** (Rust and Node 24 with pnpm)

```sh
make build
./server/target/release/bailee
```

Then send mail to `localhost:1025` and open <http://localhost:8025>.

## Using it in tests

```sh
# Wait up to 10 s for a message to jane@example.com that arrived after the test started
curl "localhost:8025/api/messages/latest?to=jane@example.com&since=$START_MS&wait=10s"

# Pull the verification code or the confirmation link out of it
curl "localhost:8025/api/messages/$ID/codes"                   # 4–8 digit codes
curl "localhost:8025/api/messages/$ID/codes?pattern=token=(\w%2B)"
curl "localhost:8025/api/messages/$ID/links"
```

`latest` takes the same filters as the list endpoint: `to`, `from`, `subject`, `project`, `q`, `contains`, `since` (RFC 3339 or epoch milliseconds) and `after` (a message id). Without `wait` it answers immediately. With `wait` (`500ms`, `10s`, `2m`, max 120 s) it returns as soon as a match arrives, or `404` when time runs out.

For per-test containers in Node.js, Python, Go or Java, see [Testcontainers](docs/testcontainers.md).

### With AI agents (MCP)

bailee serves a [Model Context Protocol](https://modelcontextprotocol.io) endpoint at `/mcp` (Streamable HTTP). With Claude Code:

```sh
claude mcp add --transport http bailee http://localhost:8025/mcp
```

Then ask things like "sign up on localhost:3000 and confirm the email". The agent can call `wait_for_message` and `extract_links` itself. Tools: `get_server_info`, `list_messages`, `wait_for_message`, `get_message`, `get_raw_message`, `extract_links`, `extract_codes`, `check_links`, `list_mailboxes`, `mark_read`, `delete_messages` and `release_message`.

If `--ui-auth` is set, pass the credentials as a header: `--header "Authorization: Basic $(printf user:pass | base64)"`.

### Coming from MailHog

Swap the image or binary and keep your ports. These endpoints respond in MailHog's JSON format:

| Method | Path |
|---|---|
| GET / DELETE | `/api/v1/messages` |
| GET / DELETE | `/api/v1/messages/{id}` |
| GET | `/api/v1/messages/{id}/download`, `/api/v1/messages/{id}/mime/part/{index}/download` |
| POST | `/api/v1/messages/{id}/release` |
| GET | `/api/v2/messages?start=&limit=` |
| GET | `/api/v2/search?kind=from\|to\|containing&query=` |
| GET | `/api/v2/outgoing-smtp` |

MailHog's Jim (chaos monkey) isn't implemented.

## Configuration

Every flag can also be set through an environment variable.

| Flag | Env | Default | |
|---|---|---|---|
| `--smtp` | `BAILEE_SMTP` | `0.0.0.0:1025` | SMTP listen address |
| `--http` | `BAILEE_HTTP` | `0.0.0.0:8025` | Web UI and API listen address |
| `--max-messages` | `BAILEE_MAX_MESSAGES` | `5000` | Oldest messages are dropped beyond this |
| `--max-size-mb` | `BAILEE_MAX_SIZE_MB` | `32` | Larger messages are rejected |
| `--storage` | `BAILEE_STORAGE` | in memory | Directory to persist messages in |
| `--relay-config` | `BAILEE_RELAY_CONFIG` | | JSON file with release targets |
| `--relay` | `BAILEE_RELAY` | | `NAME=URL` release target, repeatable or comma-separated |
| `--relay-allow-any` | `BAILEE_RELAY_ALLOW_ANY` | off | Let the MailHog release API send to any server |
| `--ui-auth` | `BAILEE_UI_AUTH` | | `user:password` for HTTP basic auth on the UI and API |
| `--max-age` | `BAILEE_MAX_AGE` | | Delete messages older than this, e.g. `30m`, `12h`, `7d` |
| `--smtp-tls` | `BAILEE_SMTP_TLS` | off | Offer STARTTLS on the SMTP port |
| `--smtp-require-tls` | `BAILEE_SMTP_REQUIRE_TLS` | off | Reject `AUTH`, `MAIL` and `RCPT` until the client uses STARTTLS |
| `--smtps` | `BAILEE_SMTPS` | | Also listen for implicit-TLS SMTP, e.g. `0.0.0.0:1465` |
| `--tls-cert`, `--tls-key` | `BAILEE_TLS_CERT`, `BAILEE_TLS_KEY` | self-signed | PEM certificate chain and key for STARTTLS and SMTPS |
| `--webhook` | `BAILEE_WEBHOOK` | | URL to POST each new message to, repeatable or comma-separated |
| `--webhook-secret` | `BAILEE_WEBHOOK_SECRET` | | Sign webhook requests with HMAC-SHA256 |
| `--public-url` | `BAILEE_PUBLIC_URL` | | URL of the web UI, for links in webhook messages |
| `--hostname` | `BAILEE_HOSTNAME` | `bailee` | Name in the SMTP greeting |

With Docker, persist messages with `-v bailee-data:/data -e BAILEE_STORAGE=/data`.

### TLS

Most apps talk plain SMTP to a local catcher, so TLS is off by default. Turn it on to test an app that insists on encryption: `--smtp-tls` offers STARTTLS, `--smtps 0.0.0.0:1465` adds an implicit-TLS port, and `--smtp-require-tls` makes encryption mandatory.

Without `--tls-cert`, bailee generates a self-signed certificate for `localhost`, `127.0.0.1` and `--hostname` at startup. Clients reject it unless told to trust it, so fetch it from `/api/smtp/certificate.pem` and pass it as the CA (with nodemailer: `tls: { ca }`). STARTTLS is opt-in for this reason: nodemailer and many other clients upgrade automatically whenever it is offered, and would then fail on the unknown certificate.

### Webhooks

`--webhook URL` posts every new message. Slack (`hooks.slack.com`) and Discord webhook URLs get a chat message linking to the UI (set `--public-url`). Any other URL gets JSON:

```json
{ "event": "message.received", "message": { "id": "…", "subject": "…", "from": […], "envelope_to": […], … }, "url": "https://mail.dev.example/#…" }
```

With `--webhook-secret`, each request has `X-Bailee-Timestamp` and `X-Bailee-Signature: sha256=<hex>`, the HMAC-SHA256 of `"<timestamp>.<body>"`. Failed deliveries are retried twice.

### Releasing to a real inbox

Configure one or more upstream servers, then use the send button in the UI or `POST /api/messages/{id}/release`:

```json
{
  "gmail": {
    "host": "smtp.gmail.com", "port": 587, "tls": "starttls",
    "username": "me@gmail.com", "password": "app-password",
    "email": "me@gmail.com"
  }
}
```

`tls` is `none`, `opportunistic` (the default), `starttls` or `tls` (implicit TLS, the default on port 465). `email` is the default recipient. Without it, the original recipients are used. MailHog's `outgoing-smtp` JSON format works too. You can also pass a URL: `--relay gmail=smtp://user:pass@smtp.gmail.com:587?tls=required` (`smtp://` is plain, `smtps://` is implicit TLS).

For safety, MailHog's release API only sends to configured relays unless `--relay-allow-any` is set.

### Grouping by project

Add an `X-Bailee-Project: my-app` header to outgoing mail (in your dev config) and bailee groups those messages in the sidebar. Filter the API with `?project=my-app`.

### Kubernetes

A Helm chart is published with every release:

```sh
helm install mail oci://ghcr.io/bran0h/charts/bailee \
  --set persistence.enabled=true --set maxAge=7d \
  --set uiAuth.enabled=true --set uiAuth.password=change-me
```

Apps in the cluster send to `mail-bailee:1025`. The chart runs one replica as a non-root user with a read-only filesystem. It covers persistence, basic auth, relays and the webhook secret (kept in a Secret), SMTP TLS from a `kubernetes.io/tls` Secret, and an ingress for the UI; see [values.yaml](charts/bailee/values.yaml).

## API

All endpoints return JSON unless noted.

| Method | Path | |
|---|---|---|
| GET | `/api/messages?q=&to=&from=&subject=&project=&contains=&since=&after=&offset=&limit=` | List, newest first: `total`, `unread`, `items` |
| DELETE | `/api/messages` | Delete all |
| POST | `/api/messages/read` | Mark all as read |
| POST | `/api/messages/bulk` | `{"ids": [...], "action": "delete" \| "read" \| "unread"}` |
| GET | `/api/messages/latest?…&wait=` | Newest matching message (see above) |
| GET | `/api/messages/{id}` | Summary plus headers, text body and attachments |
| PATCH | `/api/messages/{id}` | `{"read": true}` |
| DELETE | `/api/messages/{id}` | Delete one |
| GET | `/api/messages/{id}/raw[?download=1]` | Raw RFC 5322 source |
| GET | `/api/messages/{id}/html[?theme=dark][&source=1]` | Rendered HTML (sandboxed), or the original source as text |
| GET | `/api/messages/{id}/links` | Links (with anchor text) and images (with alt) |
| GET | `/api/messages/{id}/codes[?pattern=]` | Verification codes or regex matches |
| POST | `/api/messages/{id}/check-links` | Resolve every link and image and report status |
| GET | `/api/messages/{id}/deliverability` | DKIM result and spam score with matched rules |
| POST | `/api/messages/{id}/release` | `{"relay": "name", "to": [...]}` |
| GET | `/api/messages/{id}/attachments/{index}` | Download an attachment |
| POST | `/api/messages/{id}/attachments/{index}/open` | Import an attached email as a message |
| GET | `/api/messages/{id}/cid/{content-id}` | Inline part |
| GET | `/api/mailboxes` | Counts per recipient and project |
| GET | `/api/relays` | Configured relays (no credentials) |
| GET | `/api/info` | Version, SMTP address, counts, persistence |
| GET | `/api/smtp/certificate.pem` | The SMTP TLS certificate, when TLS is on |
| WS | `/api/events` | `created`, `updated`, `deleted` and `cleared` events |
| POST | `/mcp` | Model Context Protocol endpoint |
| GET | `/metrics` | Prometheus metrics (text) |
| GET | `/healthz` | `ok`, never behind auth |

The link checker makes outbound requests from the machine bailee runs on, and only when someone asks for it.

## Benchmark

bailee against MailHog v1.0.1, the median of 7 rounds of `bench/run.sh`: 20,000 messages of about 5 KB sent over 50 SMTP connections, then 300 list and 100 search requests through MailHog's own v2 API, which both serve.

| | bailee | MailHog v1.0.1 |
|---|---:|---:|
| SMTP throughput | **24,345 msg/s** | 2,302 msg/s |
| SMTP latency p50 / p99 | **1.9 / 4.0 ms** | 12.9 / 69.9 ms |
| List 50 messages p50 / p99 | 2.1 / **4.0 ms** | **1.5** / 5.1 ms |
| Search p50 / p99 | **6.6 / 9.7 ms** | 9.3 / 15.7 ms |
| Memory, idle | **2.2 MiB** | 13.0 MiB |
| Memory with 20,000 messages | **177 MiB** | 556 MiB |

Both ran natively on arm64 in Docker with 2 CPUs and 2 GB each, on an Apple M3 Pro with Docker 29.6.2. The load generator ran in the same Docker network. MailHog was built from source because its image is amd64-only and would otherwise run emulated. MailHog is still slightly faster at listing in the median: it keeps messages pre-parsed in its own JSON shape, while bailee converts them per request. Run `bench/run.sh` to reproduce; numbers vary between machines and runs.

## Keyboard shortcuts

`j` / `k` next and previous · `/` search · `u` toggle unread · `x` select · `⌫` delete · `Esc` close or clear selection

## Development

```sh
make dev-server   # cargo run (SMTP :1025, API :8025)
make dev-ui       # Nuxt with hot reload on :3000, proxies /api to :8025
```

- `pnpm typecheck` in `ui/` type-checks the UI.
- `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` in `server/` run the Rust checks, the same ones CI runs.
- `scripts/smoke-test.py server/target/release/bailee` runs the end-to-end test.
- `scripts/demo.py` fills a running bailee with realistic demo mail (fictional brands), as in the screenshot.
- `bench/run.sh` runs the benchmark against MailHog (needs Docker).

The UI is embedded at compile time, so run `pnpm generate` before `cargo build --release`. `make build` does both. A build without the UI still serves the API and logs a warning.

Commits follow [Conventional Commits](https://www.conventionalcommits.org). Pushing a `v*` tag that matches `server/Cargo.toml` builds the release binaries, the Docker image, the Helm chart and the Homebrew formula, with release notes from the commits since the last tag (`git cliff -o CHANGELOG.md` updates the changelog).

## Changelog

See [CHANGELOG.md](CHANGELOG.md), generated from the commit history.

## License

[MIT](LICENSE)
