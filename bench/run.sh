#!/usr/bin/env bash
# Benchmark bailee against MailHog v1.0.1 under identical conditions: both run
# natively (MailHog is built from source, its image is amd64-only) in Docker
# with the same CPU and memory limits, and the load generator runs in the same
# Docker network, so Docker Desktop's port forwarding is not in the path.
#
#   bench/run.sh                     # 20,000 messages, 50 connections, 5 rounds
#   MESSAGES=50000 CPUS=1 bench/run.sh
#   BAILEE_IMAGE=bailee:dev bench/run.sh
set -euo pipefail
cd "$(dirname "$0")"

ROUNDS=${ROUNDS:-5}
MESSAGES=${MESSAGES:-20000}
CONNECTIONS=${CONNECTIONS:-50}
SIZE=${SIZE:-6000}
CPUS=${CPUS:-2}
MEMORY=${MEMORY:-2g}
BAILEE_IMAGE=${BAILEE_IMAGE:-ghcr.io/bran0h/bailee:latest}
NET=bailee-bench
OUT=.build
mkdir -p "$OUT"

if [ -z "${SUMMARY_ONLY:-}" ]; then
echo "› building the load generator (linux)"
docker run --rm -v "$PWD":/src -v bailee-bench-cargo:/usr/local/cargo/registry -w /src \
  rust:1-slim cargo build --release --quiet --target-dir /src/$OUT/target
if [ ! -x "$OUT/MailHog" ]; then
  echo "› building MailHog v1.0.1 from source (vendored dependencies)"
  docker run --rm -v "$PWD/$OUT":/out -e CGO_ENABLED=0 -e GO111MODULE=off -e GOPATH=/go golang:1.24 sh -c '
    mkdir -p /go/src/github.com/mailhog && cd /go/src/github.com/mailhog &&
    git clone -q --depth 1 --branch v1.0.1 https://github.com/mailhog/MailHog.git &&
    cd MailHog && go build -o /out/MailHog .'
fi
docker pull -q "$BAILEE_IMAGE" >/dev/null || true
fi

docker network create "$NET" >/dev/null 2>&1 || true
cleanup() { docker rm -f bench-server >/dev/null 2>&1 || true; docker network rm "$NET" >/dev/null 2>&1 || true; }
trap cleanup EXIT

RESULTS=$OUT/results.txt
[ -n "${SUMMARY_ONLY:-}" ] || : > "$RESULTS"

# Memory in MiB, from the container's cgroup usage.
mem() {
  docker stats --no-stream --format '{{.MemUsage}}' bench-server | cut -d/ -f1 | xargs |
    awk '/GiB/ {printf "%.1f", $1*1024; next} /MiB/ {printf "%.1f", $1+0; next} /[kK]i?B/ {printf "%.1f", $1/1024}'
}

run() {
  local name=$1; shift
  docker rm -f bench-server >/dev/null 2>&1 || true
  docker run -d --name bench-server --network "$NET" --cpus "$CPUS" --memory "$MEMORY" "$@" >/dev/null
  for _ in $(seq 50); do
    docker run --rm --network "$NET" curlimages/curl -sf -o /dev/null http://bench-server:8025/api/v2/messages && break
    sleep 0.2
  done
  local idle; idle=$(mem)
  echo "--- $name ($(docker image inspect --format '{{.Architecture}}' "$(docker inspect -f '{{.Image}}' bench-server)"), ${CPUS} CPUs), round $round"
  local out; out=$(docker run --rm --network "$NET" -v "$PWD/$OUT/target/release":/b:ro debian:stable-slim \
    /b/bailee-bench --smtp bench-server:1025 --http bench-server:8025 \
    --messages "$MESSAGES" --connections "$CONNECTIONS" --size "$SIZE")
  echo "$out" | grep -v '^RESULT'
  local used; used=$(mem)
  echo "memory   ${idle} MiB idle, ${used} MiB with $MESSAGES messages"
  echo "$name|$(echo "$out" | grep '^RESULT' | cut -d' ' -f2-) mem_idle=$idle mem_full=$used" >> "$RESULTS"
  docker rm -f bench-server >/dev/null
}

# Alternate the servers each round so background noise hits both alike.
# SUMMARY_ONLY=1 re-prints the table from the last run's results.
[ -n "${SUMMARY_ONLY:-}" ] && ROUNDS=0
for ((round = 1; round <= ROUNDS; round++)); do  # not seq: on macOS `seq 0` yields 1 0
  run "bailee" -e BAILEE_MAX_MESSAGES=10000000 "$BAILEE_IMAGE"
  run "MailHog" -v "$PWD/$OUT/MailHog":/MailHog:ro alpine:3 /MailHog
done

# Median of each metric per server.
median() { sort -n | awk '{a[NR]=$1} END {print (NR%2 ? a[(NR+1)/2] : (a[NR/2]+a[NR/2+1])/2)}'; }
metric() { grep "^$1|" "$RESULTS" | cut -d'|' -f2 | tr ' ' '\n' | grep "^$2=" | cut -d= -f2 | median; }
echo
echo "Median of $(grep -c '^bailee|' "$RESULTS") rounds: $MESSAGES messages of ~$((SIZE / 1024)) KB, $CONNECTIONS connections, ${CPUS} CPUs per server"
echo
echo "| | bailee | MailHog v1.0.1 |"
echo "|---|---:|---:|"
row() { echo "| $1 | $(metric bailee "$2") $3 | $(metric MailHog "$2") $3 |"; }
row "SMTP throughput" smtp_rate "msg/s"
row "SMTP latency p50" smtp_p50 ms
row "SMTP latency p99" smtp_p99 ms
row "List 50 messages p50 (/api/v2/messages)" list_p50 ms
row "List 50 messages p99" list_p99 ms
row "Search p50 (/api/v2/search)" search_p50 ms
row "Search p99" search_p99 ms
row "Memory, idle" mem_idle MiB
row "Memory with $MESSAGES messages" mem_full MiB
