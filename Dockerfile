FROM node:24-alpine AS ui
RUN corepack enable
WORKDIR /src/ui
COPY ui/package.json ui/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY ui/ ./
RUN pnpm generate

FROM rust:1-alpine AS server
RUN apk add --no-cache musl-dev
WORKDIR /src/server
COPY server/ ./
COPY --from=ui /src/ui/.output/public /src/ui/.output/public
RUN cargo build --release

FROM scratch
COPY --from=server /src/server/target/release/bailee /bailee
EXPOSE 1025 8025
ENTRYPOINT ["/bailee"]
