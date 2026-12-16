.PHONY: build ui server dev-server dev-ui run check smoke clean

build: ui server   ## Build the UI and a single release binary with it embedded

ui:
	cd ui && pnpm install --frozen-lockfile && pnpm generate

server:
	cd server && cargo build --release --locked
	@echo "→ server/target/release/bailee"

run: build
	./server/target/release/bailee

dev-server:        ## Rust server on :1025 / :8025
	cd server && cargo run

dev-ui:            ## Nuxt dev server with HMR, proxies /api to :8025
	cd ui && pnpm dev

check:            ## Everything CI checks
	cd server && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
	cd ui && pnpm typecheck

smoke: build      ## End-to-end test against the release binary
	python3 scripts/smoke-test.py server/target/release/bailee

clean:
	rm -rf server/target ui/.output ui/.nuxt
