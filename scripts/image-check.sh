#!/bin/sh
# The image, built and run as the provider runs it: its memory, its
# capabilities and the proxy's Postgres as it has them, and its tools called
# over MCP, on a repository of GitHub's.
#
#     sh scripts/image-check.sh
#
# `PODMAN` is as in `linux-check.sh`, and so is `git-explorer-check`, the
# image it finds its Postgres and its Python in. `BUILT=1` checks the image
# that was built last.
set -eu

podman=${PODMAN:-podman}
root=$(cd "$(dirname "$0")/.." && pwd)
$podman build --quiet --tag git-explorer-check --file "$root/scripts/check.Containerfile" "$root/scripts" > /dev/null
[ -n "${BUILT:-}" ] || $podman build --quiet --tag git-explorer-check-image --file "$root/Containerfile" "$root" > /dev/null

ended() { for one in tool postgres; do $podman rm --force --time 0 "git-explorer-check-$one" > /dev/null 2>&1 || true; done; }
trap ended EXIT
ended
# The proxy's Postgres: any role and any database named are taken, as one.
$podman run --detach --name git-explorer-check-postgres --sysctl net.ipv4.ip_unprivileged_port_start=0 --volume "$root/scripts:/check:ro" git-explorer-check sh -c '
    export PATH="/usr/libexec/postgresql18:$PATH"
    install -d -o postgres -g postgres /run/postgresql /data
    su postgres -c "initdb -N -D /data -U admin -A trust -E UTF8 --no-locale" > /dev/null
    echo "create database admin" | su postgres -c "postgres --single -c fsync=off -D /data postgres" > /dev/null
    exec su postgres -c "postgres -D /data -c fsync=off -c listen_addresses=127.0.0.1 -p 81"' > /dev/null
tries=0
until $podman exec git-explorer-check-postgres /usr/libexec/postgresql18/pg_isready -q -h 127.0.0.1 -p 81; do
    tries=$((tries + 1))
    [ "$tries" -lt 30 ] || { $podman logs git-explorer-check-postgres; exit 1; }
    sleep 1
done
memory=$(sed -n 's/.*"memory": \([0-9]*\).*/\1/p' "$root/.diverge/DIVERGE.md")
# Twice: the second finds what the first left, in a container of its own.
for part in first second; do
    $podman run --detach --name git-explorer-check-tool --network container:git-explorer-check-postgres --pids-limit 300 --memory "$memory" localhost/git-explorer-check-image > /dev/null
    $podman run --rm --network container:git-explorer-check-postgres --volume "$root/scripts:/check:ro" git-explorer-check python3 -B /check/image-check.py "$part" || { $podman logs git-explorer-check-tool; exit 1; }
    echo "The most memory it took: $($podman exec git-explorer-check-tool cat /sys/fs/cgroup/memory.peak) of $memory bytes."
    $podman rm --force --time 0 git-explorer-check-tool > /dev/null
done
echo "IMAGE CHECK OK"
