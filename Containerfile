# Git-Explorer's image: a musl binary on Alpine, beside the git it runs.
#
# The container proxy is NOT in this image. The provider puts it beside the
# program at run time.
#
# Build from the repository's root, which is the context, and is the crate's
# own folder:
#
#     podman build -f Containerfile .
#
# Base images are pinned by digest, so the same source builds the same
# image. Change them deliberately.

# rust:1.98.0-alpine3.24: the musl toolchain is the image's default target,
# so what it builds runs on the Alpine below.
FROM docker.io/library/rust:1.98.0-alpine3.24@sha256:a10e64dd139b7387337c7fbe8aca31b959b57b2fd4c8ae20a02cf1d6ea424dce AS build

# A C toolchain, for any dependency that compiles C.
RUN apk add --no-cache build-base

WORKDIR /build

COPY Cargo.toml Cargo.lock ./
COPY src src
COPY .diverge .diverge

RUN cargo build --release --locked -p git-explorer

# alpine:latest, by digest.
FROM docker.io/library/alpine@sha256:28bd5fe8b56d1bd048e5babf5b10710ebe0bae67db86916198a6eec434943f8b

# Git, with the certificates it knows a host by, and the shell with the
# programs it may start: `PROGRAMS` in `shell.rs`. They are GNU's own, each a
# program by itself: Alpine's are one, with much else in it.
RUN apk add --no-cache git ca-certificates-bundle bash coreutils findutils grep sed gawk diffutils file jq tree

# What the shell finds by another name.
RUN mkdir -p /usr/local/lib/git-explorer \
    && ln -s /bin/bash /usr/local/lib/git-explorer/sh \
    && ln -s /usr/bin/gawk /usr/local/lib/git-explorer/awk

# The account git runs as: one with nothing. Its number is the program's own,
# `ACCOUNT` in `run.rs`.
RUN addgroup -g 61234 explorer \
    && adduser -D -H -u 61234 -G explorer -h / -s /sbin/nologin explorer

COPY --from=build /build/target/release/git-explorer /usr/local/bin/git-explorer

# What the image says of itself, read by the registry when it is pushed.
# Copied from the source, the same bytes on every platform.
COPY .diverge /.diverge

# The program's own server, on the loopback: 8080, or whatever `PORT` names.
# Nothing is exposed: the proxy is the only thing that dials it, and it is
# beside it.

ENTRYPOINT ["/usr/local/bin/git-explorer"]
