#!/usr/bin/env bash
# Backup «Documents» to «Disk», exported from Kestic.
# Runs restic alone: it backs up, then applies the retention. It holds no password and
# asks for each one when it runs. restic comes from PATH.
set -euo pipefail

if ! command -v restic >/dev/null 2>&1; then
    echo 'restic not found in PATH.' >&2
    exit 1
fi

export RESTIC_REPOSITORY=/media/disk/repo

IFS= read -rsp 'Password of the destination «Disk»: ' RESTIC_PASSWORD || true
echo >&2
export RESTIC_PASSWORD

exclude_file="$(mktemp)"
trap 'rm -f -- "$exclude_file"' EXIT
cat > "$exclude_file" <<'KESTIC_EXCLUDES'
$HOME/.cache
*.tmp
!keep.tmp
KESTIC_EXCLUDES

backup_status=0
restic backup --tag kestic:backupbb --group-by tags --exclude-file "$exclude_file" --exclude-caches -- /home/user || backup_status=$?
# Exit code 3: some files could not be read; the snapshot exists, so the retention applies.
if [ "$backup_status" -ne 0 ] && [ "$backup_status" -ne 3 ]; then
    exit "$backup_status"
fi

restic forget --tag kestic:backupbb --group-by tags --keep-last 3 --keep-daily 7 --keep-monthly 12 --keep-within 1y
exit "$backup_status"
