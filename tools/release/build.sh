#!/bin/sh
# Builds the images of both services with the pinned MicroLink:
#
#     build.sh NEW_FOLDER [-D OPTION=VALUE...]
#
# Needs an activated ESP-IDF. The builds are in NEW_FOLDER/tailscale and /wireguard.
set -eu
[ $# -gt 0 ] || { echo "usage: build.sh NEW_FOLDER [-D OPTION=VALUE...]" >&2; exit 1; }
air=$(cd "$(dirname "$0")/../../firmware/air" && pwd)
mkdir "$1"
out=$(cd "$1" && pwd)
shift
git clone --quiet https://github.com/CamM2325/microlink "$out/microlink"
git -C "$out/microlink" checkout --quiet ebfd26ac7704
git -C "$out/microlink" apply "$air/patches/microlink.patch"
export MICROLINK_DIR="$out/microlink"
for service in tailscale wireguard; do
    idf.py -C "$air" -B "$out/$service" -D "SDKCONFIG=$out/$service/sdkconfig" \
        -D IDF_TARGET=esp32c3 -D "AIR_SERVICE=$service" "$@" build
done
