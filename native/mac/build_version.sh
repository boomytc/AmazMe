#!/bin/bash
# Reserve before signing so concurrent builds and retries cannot reuse a version.
set -euo pipefail
umask 077
registry="$HOME/Library/Application Support/AmazMe/build-versions"
mkdir -p "$registry"
day="$(TZ=Asia/Shanghai date '+%y.%m%d')"
requested="${AMAZME_VERSION:-}"
if [[ -n "$requested" ]]; then
    if [[ ! "$requested" =~ ^[0-9]{2}\.[0-9]{4}\.[1-9][0-9]*$ ]]; then
        echo 'AMAZME_VERSION must use YY.MMDD.R with a positive revision' >&2
        exit 1
    fi
    day="${requested%.*}"
fi

# Include the last bundle when upgrading from fixed .1 builds.
plist="$1/AmazMe.app/Contents/Info.plist"
previous=""
if [[ -f "$plist" ]]; then
    previous="$(plutil -extract CFBundleVersion raw "$plist")"
fi
revision=1
for entry in "$previous" "$registry/$day."*; do
    version="${entry##*/}"
    if [[ "${version%.*}" == "$day" && "${version##*.}" =~ ^[1-9][0-9]*$ ]]; then
        last="${version##*.}"
        if (( last >= revision )); then revision=$((last + 1)); fi
    fi
done
if [[ -n "$requested" ]]; then
    if (( ${requested##*.} < revision )); then
        echo "AMAZME_VERSION must be at least $day.$revision" >&2
        exit 1
    fi
    revision="${requested##*.}"
fi
while ! mkdir "$registry/$day.$revision" 2>/dev/null; do
    if [[ -n "$requested" || ! -d "$registry/$day.$revision" ]]; then
        echo "Cannot reserve AmazMe version $day.$revision" >&2
        exit 1
    fi
    revision=$((revision + 1))
done
printf '%s.%s\n' "$day" "$revision"
