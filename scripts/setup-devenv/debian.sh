#!/usr/bin/env bash

# Install tools and libraries needed to build the SPDK.
if ! (find /etc/apt/sources.list.d | grep -q git-core); then
    add-apt-repository -y -n ppa:git-core/ppa
fi
apt-get update
apt-get install -y \
    build-essential \
    clang \
    curl \
    git \
    jq \
    libaio-dev \
    libcmocka-dev \
    libjson-c-dev \
    liblz4-dev \
    meson \
    pkg-config \
    python3 \
    python3-jinja2
