#!/usr/bin/env bash
# usage: run.sh <libfrb_probe.so> <libhilody_bridge.so> <app checkout> <commit of that library>
set -euo pipefail
probe=$(realpath "$1") app=$(realpath "$2") checkout=$(realpath "$3")
cd "$(dirname "$0")"
command rm -rf lib/hilody
mkdir -p lib/hilody
git -C "$checkout" archive "$4" lib/src/rust | tar -x --strip-components=3 -C lib/hilody
dart pub get
dart run bin/two_libs.dart "$probe" "$app"
