#!/bin/sh
# Runs the interoperability tests against a checkout of
# https://github.com/tailscale/wireguard-go.
#
#   interop/run.sh <wireguard-go checkout> <empty or reusable work directory>
#
# The checkout is copied, never modified. No network access is needed once the
# Go modules are cached. Set PQ_RECORD to an absolute path to write new vectors
# for tests/wireguard_go.txt. They contain throwaway private keys.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
source=$(cd "$1" && pwd)
mkdir -p "$2"
work=$(cd "$2" && pwd)

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$work/target}"
host=$(rustc -vV | sed -n 's/^host: //p')
cargo build --locked --release --manifest-path "$here/../Cargo.toml" \
    --example interop_peer --target "$host"

rm -rf "$work/wireguard-go"
mkdir "$work/wireguard-go"
(cd "$source" && tar cf - --exclude .git .) | (cd "$work/wireguard-go" && tar xf -)
cp "$here/pq_interop_test.go" "$work/wireguard-go/device/"

export GOCACHE="${GOCACHE:-$work/go-cache}" GOTOOLCHAIN=local
export PQ_INTEROP_PEER="$CARGO_TARGET_DIR/$host/release/examples/interop_peer"
cd "$work/wireguard-go"
go test ./device -count=1 -v -run 'TestPQInterop'
