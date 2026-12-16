# bailee

[![CI](https://github.com/bran0h/bailee/actions/workflows/ci.yml/badge.svg)](https://github.com/bran0h/bailee/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A fast mail catcher for development. Point your app's SMTP at bailee and every email it sends shows up in a modern web UI, and in an API your tests can use, instead of reaching real inboxes.

It's a single ~7 MB static binary (Rust, with the Nuxt UI embedded). It's also a drop-in replacement for MailHog: the MailHog v1/v2 API is supported, so existing test suites keep working.

## Features

- **Catches everything.** An SMTP server accepts any sender, recipient and `AUTH` credentials.
- **Live web UI.** New mail appears instantly. Search, unread tracking, multi-select, keyboard shortcuts, light and dark themes, desktop notifications.
- **Realistic preview.** HTML in a sandboxed iframe (scripts blocked) at desktop, tablet and phone widths, plus a simulated dark mode. Also text, headers and source views, inline `cid:` images, attachments, `.eml` export, and opening attached emails.
- **Email checks.** Subject length, missing headers, plain-text alternative, one-click unsubscribe, Gmail's 102 KB clipping limit, images without alt, client compatibility hints (via [caniemail.com](https://www.caniemail.com)), and a broken link and image checker.
- **Built for tests.** Wait for the next matching email instead of polling, and pull out links and verification codes in one call.
- **MCP server.** AI agents (Claude Code, Cursor, …) can read, wait for and act on caught mail through `/mcp`.
- **Mailboxes.** Group mail by recipient or by an `X-Bailee-Project` header.
- **Release.** Forward a caught message to a real SMTP server to check it in a real inbox.
- **Optional persistence.** Store messages on disk (`--storage`), one `.eml` plus a `.json` sidecar each.
- **Operations.** Prometheus `/metrics`, `/healthz`, and optional basic auth for shared instances.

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
| `--hostname` | `BAILEE_HOSTNAME` | `bailee` | Name in the SMTP greeting |

With Docker, persist messages with `-v bailee-data:/data -e BAILEE_STORAGE=/data`.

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
| POST | `/api/messages/{id}/release` | `{"relay": "name", "to": [...]}` |
| GET | `/api/messages/{id}/attachments/{index}` | Download an attachment |
| POST | `/api/messages/{id}/attachments/{index}/open` | Import an attached email as a message |
| GET | `/api/messages/{id}/cid/{content-id}` | Inline part |
| GET | `/api/mailboxes` | Counts per recipient and project |
| GET | `/api/relays` | Configured relays (no credentials) |
| GET | `/api/info` | Version, SMTP address, counts, persistence |
| WS | `/api/events` | `created`, `updated`, `deleted` and `cleared` events |
| POST | `/mcp` | Model Context Protocol endpoint |
| GET | `/metrics` | Prometheus metrics (text) |
| GET | `/healthz` | `ok`, never behind auth |

The link checker makes outbound requests from the machine bailee runs on, and only when someone asks for it.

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

The UI is embedded at compile time, so run `pnpm generate` before `cargo build --release`. `make build` does both. A build without the UI still serves the API and logs a warning.

Commits follow [Conventional Commits](https://www.conventionalcommits.org). Pushing a `v*` tag that matches `server/Cargo.toml` builds the release binaries, the Docker image and the Homebrew formula.

## License

[MIT](LICENSE)
