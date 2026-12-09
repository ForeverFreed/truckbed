#!/bin/sh
# Started as root (the default): fix ownership of the writable volumes, then drop to
# PUID:PGID (default 1000:1000) so the server never runs as root.
# Started with `--user`/`user:`: run as that user unchanged.
set -eu

if [ "$(id -u)" = "0" ]; then
    PUID="${PUID:-1000}"
    PGID="${PGID:-1000}"
    if [ "$PUID" = "0" ]; then
        echo "entrypoint: refusing to run as root (PUID=0)" >&2
        exit 1
    fi
    if [ "$PGID" = "0" ]; then
        echo "entrypoint: refusing to run as the root group (PGID=0)" >&2
        exit 1
    fi
    for dir in "$TRUCKBED_CONFIG_DIR" "$TRUCKBED_DATA_DIR" "$TRUCKBED_CACHE_DIR"; do
        mkdir -p "$dir"
        # Only chown when needed, so huge existing data dirs don't slow every start.
        if [ "$(stat -c %u:%g "$dir")" != "$PUID:$PGID" ]; then
            chown -R "$PUID:$PGID" "$dir"
        fi
    done
    # Supplementary groups for GPU access: whatever groups own the passed-in render nodes.
    groups=""
    for node in /dev/dri/renderD* /dev/dri/card*; do
        [ -e "$node" ] || continue
        gid="$(stat -c %g "$node")"
        case ",$groups," in *",$gid,"*) ;; *) groups="${groups:+$groups,}$gid" ;; esac
    done
    if [ -n "$groups" ]; then
        set -- --groups="$groups" -- "$@"
    else
        set -- --clear-groups -- "$@"
    fi
    exec setpriv --reuid="$PUID" --regid="$PGID" --inh-caps=-all "$@"
fi

exec "$@"
