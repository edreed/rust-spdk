#!/usr/bin/env bash

set -euo pipefail

print_banner() {
    echo "=============================================================================="
    echo "$*"
    echo "=============================================================================="
}

build_example() {
    local EXAMPLE="$1"
    shift

    print_banner "Building ${EXAMPLE} example"
    cargo build --example "${EXAMPLE}" "$@"
    print_banner "Example ${EXAMPLE} built successfully"
    echo
}

BUILD_OPTS=()

while [[ $# -gt 0 ]]; do
    case "$1" in
    --release|-r)
        BUILD_OPTS+=("--release")
        shift
        ;;
    *)
        echo "Unknown option: $1"
        exit 1
        ;;
    esac
done

build_example bdev_aio --features="bdev-aio" "${BUILD_OPTS[@]}"
build_example bdev_all --features="bdev-malloc" "${BUILD_OPTS[@]}"
build_example bdev_hello_world --features="bdev-malloc" "${BUILD_OPTS[@]}"
build_example bdev_uring --features="bdev-uring" "${BUILD_OPTS[@]}"
build_example cli "${BUILD_OPTS[@]}"
build_example hello_world "${BUILD_OPTS[@]}"
build_example interval "${BUILD_OPTS[@]}"
build_example jsonrpc --features="json-rpc" "${BUILD_OPTS[@]}"
build_example module_echo --features="accel,bdev-module" "${BUILD_OPTS[@]}"
build_example module_null --features="accel,bdev-module" "${BUILD_OPTS[@]}"
build_example module_passthru --features="bdev-malloc,bdev-module" "${BUILD_OPTS[@]}"
build_example net_group --features="net" "${BUILD_OPTS[@]}"
build_example net_hello_world --features="net" "${BUILD_OPTS[@]}"
build_example net_resolve --features="net" "${BUILD_OPTS[@]}"
build_example nvmf --features="bdev-malloc,nvmf" "${BUILD_OPTS[@]}"
build_example reactor "${BUILD_OPTS[@]}"
build_example runtime "${BUILD_OPTS[@]}"
build_example sleep "${BUILD_OPTS[@]}"
build_example thread "${BUILD_OPTS[@]}"
build_example ublk --features="bdev-malloc,ublk" "${BUILD_OPTS[@]}"
