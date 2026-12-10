#!/usr/bin/env bash
set -eou pipefail

DOC_OPTS=()

while [[ $# -gt 0 ]]; do
    case "$1" in
    --open|-r)
        DOC_OPTS+=("--open")
        shift
        ;;
    *)
        echo "Unknown option: $1"
        exit 1
        ;;
    esac
done

rm -Rf target/doc
env RUSTDOCFLAGS="-D warnings --cfg docsrs" cargo +nightly doc --package spdk --no-deps --all-features "${DOC_OPTS[@]}"
