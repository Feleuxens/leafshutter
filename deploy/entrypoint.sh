#!/bin/sh
# The server image's entrypoint. Started as root, the image's default, it
# gives Leafshutter's data folders to Leafshutter's user (so folders mounted
# from the host work without preparing them), then runs Leafshutter as that
# user, never as root. Started as another user (Compose `user:`), it runs
# Leafshutter as that user and leaves the folders alone.
set -eu

if [ "$(id -u)" != 0 ]; then
    exec leafshutter "$@"
fi

uid="${LEAFSHUTTER_UID:-10001}"
gid="${LEAFSHUTTER_GID:-10001}"
case "$uid$gid" in
    *[!0-9]* | '')
        echo "LEAFSHUTTER_UID and LEAFSHUTTER_GID must be numbers, such as 1000" >&2
        exit 1
        ;;
esac
if [ "$uid" = 0 ] || [ "$gid" = 0 ]; then
    echo "LEAFSHUTTER_UID and LEAFSHUTTER_GID must not be 0: Leafshutter doesn't run as root" >&2
    exit 1
fi

# Only folders that belong to someone else are changed, so this costs
# nothing on later starts.
for dir in "${LEAFSHUTTER_MEDIA_DIR:-/data/media}" "${LEAFSHUTTER_UPLOAD_DIR:-/data/uploads}"; do
    mkdir -p "$dir"
    if [ "$(stat -c %u:%g "$dir")" != "$uid:$gid" ]; then
        echo "Giving $dir to user $uid and group $gid" >&2
        chown -R "$uid:$gid" "$dir"
    fi
done

# Graphics render devices passed into the container (hardware video
# encoding): keep their groups, so the worker may open them. Never root's.
groups=""
for dev in /dev/dri/renderD*; do
    [ -e "$dev" ] || continue
    group="$(stat -c %g "$dev")"
    [ "$group" = 0 ] && continue
    case ",$groups," in
        *",$group,"*) ;;
        *) groups="${groups:+$groups,}$group" ;;
    esac
done
if [ -n "$groups" ]; then
    exec setpriv --reuid="$uid" --regid="$gid" --groups="$groups" leafshutter "$@"
fi
exec setpriv --reuid="$uid" --regid="$gid" --clear-groups leafshutter "$@"
