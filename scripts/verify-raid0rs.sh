#!/usr/bin/env bash

set -euo pipefail

[ "$(id -u)" -ne 0 ] && exec sudo -E -H env PATH="${PATH}" "$0" "$@"

print_banner() {
    echo "=============================================================================="
    echo "$*"
    echo "=============================================================================="
}

GITROOT="$(git rev-parse --show-toplevel)"
SPDKRPC="${GITROOT}/scripts/spdk_rpc.sh"

LCORES="(0-3)"
CPUMASK="E"

BUILD_PROFILE=debug
BUILD_OPTS=()

BUILD_FEATURES=(bdev-malloc bdev-module json-rpc)

UBLK_TARGET=false
NVMF_TARGET=false

while [[ $# -gt 0 ]]; do
    case "$1" in
    --release|-r)
        BUILD_OPTS+=("--release")
        BUILD_PROFILE=release
        shift
        ;;
    --nvmf|n)
        BUILD_FEATURES+=(nvmf)
        NVMF_TARGET=true
        shift
        ;;
    --ublk|u)
        BUILD_FEATURES+=(ublk)
        UBLK_TARGET=true
        shift
        ;;
    *)
        echo "Unknown option: $1"
        exit 1
        ;;
    esac
done

RAID5RS="${GITROOT}/target/${BUILD_PROFILE}/examples/module_raid0"

print_banner 'Building "module_raid0" application'
cargo build --example module_raid0 --features="${BUILD_FEATURES[*]}" "${BUILD_OPTS[@]}"

print_banner 'Starting "module_raid0" application'
"$RAID5RS" --iova-mode=va --huge-dir=/mnt/hugepages --lcores="${LCORES}" --logflag=raid0rs &

sleep 1

print_banner 'Creating "malloc0" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_create -b "malloc0" 64 4096

print_banner 'Creating "malloc1" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_create -b "malloc1" 64 4096

print_banner 'Creating "malloc2" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_create -b "malloc2" 64 4096

print_banner 'Creating "Raid0Rs" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  create_raid0rs_bdev "Raid0Rs" -s 64KiB -m "${CPUMASK}" -c malloc0,malloc1,malloc2

if $UBLK_TARGET; then
    print_banner 'Creating ublk target'
    "$SPDKRPC" --plugin module_raid0_plugin ublk_create_target -m "${CPUMASK}"

    print_banner 'Creating ublk0 disk'
    "$SPDKRPC" --plugin module_raid0_plugin ublk_start_disk "Raid0Rs" 0

    # print_banner 'Writing to ublkb0 disk'
    # dd if=/dev/zero of=/dev/ublkb0 bs=1M count=64

    print_banner 'Formatting ublkb0 disk'
    mkfs.ext4 /dev/ublkb0

    print_banner 'Mounting ublkb0 disk'
    mkdir -p /mnt/raid0rs
    mount -t ext4 /dev/ublkb0 /mnt/raid0rs

    print_banner 'Performing I/O on ublkb0 disk'
    echo "This is the content of the mounted ublk0 disk:" > /mnt/raid0rs/testfile
    cat /mnt/raid0rs/testfile

    print_banner 'Unmounting ublkb0 disk'
    umount /mnt/raid0rs

    print_banner 'Deleting ublk0 disk'
    "$SPDKRPC" --plugin module_raid0_plugin ublk_stop_disk 0

    print_banner 'Deleting ublk target'
    "$SPDKRPC" --plugin module_raid0_plugin ublk_destroy_target
fi

print_banner 'Destroying "Raid0Rs" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  destroy_raid0rs_bdev "Raid0Rs"

print_banner 'Destroying "malloc2" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_delete "malloc2"

print_banner 'Destroying "malloc1" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_delete "malloc1"

print_banner 'Destroying "malloc0" BDev'
"$SPDKRPC" --plugin module_raid0_plugin  bdev_malloc_delete "malloc0"

print_banner 'Stopping "module_raid0" application'
"$SPDKRPC" --plugin module_raid0_plugin  spdk_kill_instance SIGINT
