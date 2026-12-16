.PHONY: build ui server dev-server dev-ui run clean

build: ui server   ## Build the UI and a single release binary with it embedded

ui:
	cd ui && pnpm install --frozen-lockfile && pnpm generate

server:
	cd server && cargo build --release
	@echo "→ server/target/release/bailee"

run: build
	./server/target/release/bailee

dev-server:        ## Rust server on :1025 / :8025
	cd server && cargo run

dev-ui:            ## Nuxt dev server with HMR, proxies /api to :8025
	cd ui && pnpm dev

clean:
	rm -rf server/target ui/.output ui/.nuxt
