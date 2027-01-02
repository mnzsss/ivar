#!/bin/sh
# Deterministic report preflight and publication for the Linux host runner.
set -eu
export LC_ALL=C
umask 077

fail() {
    printf '%s\n' "$1" >&2
    exit 1
}

valid_id() {
    [ "${#1}" -eq 64 ] || return 1
    case $1 in *[!0-9a-f]*) return 1 ;; esac
}

regular() {
    [ ! -L "$1" ] && [ -f "$1" ]
}

substantive_body() {
    awk '/[^[:space:][:cntrl:]]/ { found = 1; exit } END { exit !found }'
}

directory_or_missing() {
    [ ! -L "$1" ] && { [ ! -e "$1" ] || { [ -d "$1" ] && [ -x "$1" ]; }; }
}

case "${1-}:$#" in
    check:4|publish:6) ;;
    *) fail 'Invalid report-state invocation' ;;
esac
operation=$1
hall=$2
snapshot=$3
ids_file=$4
case $hall in
    /*) ;;
    *) fail 'Expected an absolute hall path' ;;
esac
valid_id "$snapshot" || fail 'Invalid snapshot ID'
regular "$ids_file" || fail 'Invalid event ID file'
# Read the bytes without shell interpretation and validate before sorting.
ids=$(awk '
    length != 64 || /[^0-9a-f]/ { exit 1 }
    { print }
    END { if (NR == 0) exit 1 }
' < "$ids_file") || fail 'Invalid event IDs'
ids=$(printf '%s\n' "$ids" | sort -u)

if [ "$operation" = publish ]; then
    tool=$5
    draft=$6
    case $tool in codex|claude|opencode) ;; *) fail 'Invalid tool' ;; esac
    regular "$draft" || fail 'Invalid draft file'
    substantive_body < "$draft" || fail 'Empty report draft'
fi

base=$hall/.ivar/agents/state/meditate-memory
for dir in "$hall" "$hall/.ivar" "$hall/.ivar/agents" "$hall/.ivar/agents/state" "$base"; do
    directory_or_missing "$dir" || fail 'Invalid report directory'
done
[ -d "$hall" ] || fail 'Missing hall directory'

read_header() {
    IFS= read -r line && [ "$line" = "# Meditate $1" ] || return 1
    while IFS= read -r line; do
        case "$line" in
            ---) return 0 ;;
            'event '*) valid_id "${line#event }" || return 1; printf '%s\n' "${line#event }" ;;
            *) return 1 ;;
        esac
    done
    return 1
}

validated_header() {
    regular "$1" || return 1
    digest=${1##*/}
    digest=${digest%.md}
    valid_id "$digest" || return 1
    # Linux byte reads through awk preserve NUL bytes. POSIX shell read can
    # discard them, so reject them in the header before interpreting it.
    awk '
        body && /[^[:space:][:cntrl:]]/ { found = 1; exit }
        body { next }
        /\x00/ { exit 1 }
        /^---$/ { body = 1 }
        END { exit !found }
    ' < "$1" || return 1
    header=$(read_header "$digest" < "$1") || return 1
    [ -n "$header" ] || return 1
    printf '%s\n' "$header" | awk '
        length != 64 || /[^0-9a-f]/ || (NR > 1 && ("x" $0) <= previous) { exit 1 }
        { previous = "x" $0; print }
    '
}

inspect() {
    existing=
    remaining=$ids
    for provider in codex claude opencode; do
        dir=$base/$provider/meditate-memory
        directory_or_missing "$base/$provider" && directory_or_missing "$dir" ||
            fail 'Invalid report directory'
        # An unreadable directory otherwise looks like an empty glob.
        [ ! -d "$dir" ] || [ -r "$dir" ] || fail 'Unreadable report directory'
        for report in "$dir"/*.md; do
            [ -e "$report" ] || [ -L "$report" ] || continue
            header=$(validated_header "$report") || fail 'Invalid or incomplete report'
            if [ "${report##*/}" = "$snapshot.md" ]; then
                [ "$header" = "$ids" ] || fail 'Conflicting event IDs for snapshot'
                if [ -z "$existing" ]; then existing=$report; fi
            fi
            remaining=$(printf '%s\n\n%s\n' "$header" "$remaining" |
                awk '!NF { current = 1; next } !current { seen[$0] = 1; next } !($0 in seen)')
        done
    done
    if [ -n "$existing" ]; then
        printf 'existing\t%s\n' "$existing"
    elif [ -z "$remaining" ]; then
        printf 'seen\n'
    else
        printf 'new\n'
    fi
}

result=$(inspect) || exit 1
if [ "$operation" = check ] || [ "$result" != new ]; then
    printf '%s\n' "$result"
    exit 0
fi

dir=$base/$tool/meditate-memory
final=$dir/$snapshot.md
mkdir -p -- "$dir" || fail 'Could not create report directory'
temporary=$(mktemp -- "$dir/.report.XXXXXXXXXX") || fail 'Could not create temporary report'
trap 'rm -f -- "$temporary"' EXIT
trap 'exit 1' HUP INT TERM
{
    printf '# Meditate %s\n' "$snapshot" &&
        printf '%s\n' "$ids" | sed 's/^/event /' &&
        printf '%s\n' '---' &&
        cat -- "$draft"
} > "$temporary" || fail 'Could not write report'
# Check the staged body too, in case the draft changed after preflight.
sed '1,/^---$/d' "$temporary" | substantive_body || fail 'Empty report body'
if ln -T -- "$temporary" "$final" 2>/dev/null; then
    printf 'published\t%s\n' "$final"
else
    header=$(validated_header "$final") || fail 'Could not publish a complete report'
    [ "$header" = "$ids" ] || fail 'Competing report has conflicting event IDs'
    printf 'existing\t%s\n' "$final"
fi
