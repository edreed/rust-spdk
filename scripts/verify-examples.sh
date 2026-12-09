#!/usr/bin/env bash

set -euo pipefail

print_banner() {
    echo "=============================================================================="
    echo "$*"
    echo "=============================================================================="
}

print_banner_minor() {
    echo "------------------------------------------------------------------------------"
    echo "$*"
    echo "------------------------------------------------------------------------------"
}

run_example() {
    local EXAMPLE="$1"
    shift

    print_banner "Running ${EXAMPLE} example"
    cargo run --example "${EXAMPLE}" "$@"
    print_banner "Example ${EXAMPLE} completed successfully"
    echo
}

verify_jsonrpc() {
    local JSONRPC="${GITROOT}/target/${BUILD_PROFILE}/examples/jsonrpc"

    print_banner_minor 'Building "jsonrpc" application'
    cargo build --example jsonrpc --features=json-rpc "${BUILD_OPTS[@]}"

    print_banner_minor 'Starting "jsonrpc" application'
    "$JSONRPC" "${COMMON_ARGS[@]}" &

    sleep 1

    print_banner_minor 'Calling "hello_world" RPC function'
    "$SPDKRPC" --plugin jsonrpc_plugin hello_world

    print_banner_minor 'Calling "print_message" RPC function'
    "$SPDKRPC" --plugin jsonrpc_plugin print_message "Hello, There!"

    print_banner_minor 'Calling "add_two" RPC function'
    "$SPDKRPC" --plugin jsonrpc_plugin add_two 41 1

    print_banner_minor 'Calling "guess_number" RPC function'
    "$SPDKRPC" --plugin jsonrpc_plugin guess_number 5

    print_banner_minor 'Stopping "jsonrpc" application'
    "$SPDKRPC" --plugin jsonrpc_plugin spdk_kill_instance SIGINT
}

GITROOT="$(git rev-parse --show-toplevel)"
SPDKRPC="${GITROOT}/scripts/spdk_rpc.sh"

COMMON_ARGS=("--iova-mode=va" "--huge-dir=/mnt/hugepages")

BUILD_PROFILE=debug
BUILD_OPTS=()

while [[ $# -gt 0 ]]; do
    case "$1" in
    --release|-r)
        BUILD_OPTS+=("--release")
        BUILD_PROFILE=release
        shift
        ;;
    *)
        echo "Unknown option: $1"
        exit 1
        ;;
    esac
done

run_example bdev_aio --features="bdev-aio" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example bdev_all --features="bdev-malloc" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example bdev_hello_world --features="bdev-malloc" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example bdev_uring --features="bdev-uring" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example cli "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}" --block-size=4096 --create-new
run_example env "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}" --lcores="(0-3)"
run_example hello_world "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example interval "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example module_echo --features="accel,bdev-module" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}" --lcores="(0,1)"
run_example module_null --features="accel,bdev-module" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example module_passthru --features="bdev-malloc,bdev-module" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example net_resolve --features="net" "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example reactor "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example runtime "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example sleep "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"
run_example thread "${BUILD_OPTS[@]}" -- "${COMMON_ARGS[@]}"

verify_jsonrpc
