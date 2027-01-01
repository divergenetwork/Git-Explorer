# What the Linux check runs in: the image's own build stage, with the git
# the image runs, git's own server to clone from, a Postgres for the store,
# Python to try what confines git, and clippy.
#
# Built by `scripts/linux-check.sh`, and not released.

FROM docker.io/library/rust:1.98.0-alpine3.24@sha256:a10e64dd139b7387337c7fbe8aca31b959b57b2fd4c8ae20a02cf1d6ea424dce

RUN apk add --no-cache build-base git git-daemon openssl python3 postgresql18 \
    && rustup component add clippy
