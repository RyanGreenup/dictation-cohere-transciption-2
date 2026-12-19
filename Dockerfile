# syntax=docker/dockerfile:1
ARG BUILD_BACKEND=cuda
FROM rust:1.97.1-slim-bookworm AS rust-toolchain
FROM ubuntu:24.04 AS base-cpu
FROM nvidia/cuda:12.9.1-devel-ubuntu24.04 AS base-cuda

FROM base-${BUILD_BACKEND} AS build
ARG BUILD_BACKEND
ARG CUDA_ARCHITECTURES
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential ca-certificates cmake pkg-config libasound2-dev \
    && rm -rf /var/lib/apt/lists/*
COPY --from=rust-toolchain /usr/local/rustup /usr/local/rustup
COPY --from=rust-toolchain /usr/local/cargo/bin /usr/local/cargo/bin
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates/ crates/
COPY scripts/build-release.sh scripts/build-release.sh
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,sharing=locked \
    bash scripts/build-release.sh "$BUILD_BACKEND" local

FROM scratch AS binary
COPY --from=build /src/dist/cohere-dictation /cohere-dictation
