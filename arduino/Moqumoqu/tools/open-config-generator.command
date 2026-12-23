#!/bin/sh
dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
file="$dir/moqumoqu-config-generator.html"
if command -v open >/dev/null 2>&1; then
    open "$file"
elif command -v xdg-open >/dev/null 2>&1; then
    xdg-open "$file"
else
    printf '%s\n' "$file"
fi
