# bailee

A fast email-testing tool for development, in the spirit of MailHog. Point your app's SMTP at bailee, and every message it sends shows up in a web UI instead of reaching a real inbox.

- **Rust** server (tokio + axum): SMTP catcher, JSON API and live WebSocket feed
- **Nuxt** UI, embedded into the binary. One ~3.5 MB executable, no runtime dependencies
- HTML preview in a sandboxed iframe (scripts blocked) with desktop, tablet and phone widths. Also text, headers and raw source views
- Inline `cid:` images, attachment downloads, `.eml` export
- Live updates, unread tracking, search, desktop notifications, light and dark themes
- Keyboard: `j`/`k` navigate · `/` search · `u` toggle unread · `⌫` delete · `Esc` close

## Quick start

```sh
make build                      # pnpm generate + cargo build --release
./server/target/release/bailee  # SMTP :1025, UI http://localhost:8025
```

Or with Docker:

```sh
docker build -t bailee .
docker run --rm -p 1025:1025 -p 8025:8025 bailee
```

## Configuration

| Flag | Env | Default |
|---|---|---|
| `--smtp` | `BAILEE_SMTP` | `0.0.0.0:1025` |
| `--http` | `BAILEE_HTTP` | `0.0.0.0:8025` |
| `--max-messages` | `BAILEE_MAX_MESSAGES` | `5000` (oldest are dropped) |
| `--max-size-mb` | `BAILEE_MAX_SIZE_MB` | `32` |
| `--hostname` | `BAILEE_HOSTNAME` | `bailee` |

The SMTP server accepts any sender and recipient, and any `AUTH PLAIN/LOGIN/CRAM-MD5` credentials. It doesn't offer TLS. Messages are kept in memory only.

## API

| Method | Path | |
|---|---|---|
| GET | `/api/messages?q=&offset=&limit=` | list, newest first (`total`, `unread`, `items`) |
| DELETE | `/api/messages` | delete all |
| POST | `/api/messages/read` | mark all as read |
| GET | `/api/messages/{id}` | summary + headers, text, attachments |
| PATCH | `/api/messages/{id}` | `{"read": true}` |
| DELETE | `/api/messages/{id}` | delete one |
| GET | `/api/messages/{id}/raw[?download=1]` | raw RFC 5322 source |
| GET | `/api/messages/{id}/html` | rendered HTML body (sandboxed CSP) |
| GET | `/api/messages/{id}/attachments/{index}` | download attachment |
| GET | `/api/messages/{id}/cid/{content-id}` | inline part |
| GET | `/api/info` | version, SMTP address, counts |
| WS | `/api/events` | `created` / `updated` / `deleted` / `cleared` events |

## Development

```sh
make dev-server   # cargo run (SMTP :1025, API :8025)
make dev-ui       # Nuxt with HMR on :3000, proxies /api to :8025
```

Set `BAILEE_API` to point the Nuxt dev proxy at a different server. Run `pnpm typecheck` in `ui/` to type-check the UI.
