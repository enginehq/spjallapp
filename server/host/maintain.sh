# Read in by admin.sh and backup.sh. Both stop something for a while. Only one of them does so at a
# time, and afterwards what was running before runs again, and nothing else.

command -v flock >/dev/null || { echo "flock is missing. It comes with util-linux" >&2; exit 1; }
# The system lets go of it when the script is gone, however that ended.
exec 9>.lock
if ! flock -n 9; then
    echo "Waiting until the other admin.sh or backup.sh is done" >&2
    flock 9
fi

stopped=
# Stops those of the given services that run.
pause() {
    # What fails and starts again and again is meant to run as well.
    running=$(docker compose ps --services --status running --status restarting)
    for name; do
        if echo "$running" | grep -qx "$name"; then stopped="$stopped $name"; fi
    done
    [ -z "$stopped" ] || docker compose stop $stopped
}
resume() { [ -z "$stopped" ] || docker compose start $stopped; }
# Some shells do not run what is set for EXIT when they are told to stop.
trap 'exit 1' HUP INT TERM
