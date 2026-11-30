#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-only
# Copyright (C) 2026 hoshimiyatenka
#
# Check every relative Markdown link in README.md and docs/**/*.md.
#
# A link target is "relative" when it is not an absolute URL, not a same-page
# anchor (#...), not an absolute filesystem path and not protocol-relative.
# Fragments are stripped before the file existence check, so
# `docs/workflows/Q-ci.md#jobs` only checks `docs/workflows/Q-ci.md`.
#
# Exit status: 0 when every relative link resolves, 1 when at least one is
# broken. Links inside fenced code blocks are ignored.

set -u

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd) || exit 1
root=$(CDPATH= cd -- "$script_dir/.." && pwd) || exit 1
cd "$root" || exit 1

file_list=$(mktemp) || exit 1
link_list=$(mktemp) || exit 1
trap 'rm -f "$file_list" "$link_list"' EXIT HUP INT TERM

{
    printf '%s\n' README.md
    find docs -type f -name '*.md' 2>/dev/null
} | sort -u > "$file_list"

checked_files=0
total_links=0
broken_links=0

while IFS= read -r file; do
    [ -f "$file" ] || continue
    checked_files=$((checked_files + 1))

    # Print "line<TAB>target" for every inline link, skipping fenced code.
    awk '
        /^[[:space:]]*```/ { in_code = !in_code; next }
        in_code { next }
        {
            line = $0
            while ((start = index(line, "](")) > 0) {
                line = substr(line, start + 2)
                end = index(line, ")")
                if (end == 0) break
                printf "%d\t%s\n", FNR, substr(line, 1, end - 1)
                line = substr(line, end + 1)
            }
        }
    ' "$file" > "$link_list"

    while IFS='	' read -r lineno target; do
        total_links=$((total_links + 1))

        # Drop an optional Markdown title: (path "title").
        target=$(printf '%s' "$target" | sed 's/[[:space:]].*$//')
        # Strip <...> wrappers.
        target=$(printf '%s' "$target" | sed 's/^<//; s/>$//')
        # Strip a fragment or query.
        target=$(printf '%s' "$target" | sed 's/[#?].*$//')

        [ -n "$target" ] || continue
        case "$target" in
            http://*|https://*|mailto:*|ftp://*|//*|/*)
                continue
                ;;
        esac

        dir=$(dirname -- "$file")
        if [ "$dir" = "." ]; then
            resolved=$target
        else
            resolved=$dir/$target
        fi

        if [ ! -e "$resolved" ]; then
            printf 'BROKEN %s:%s -> %s\n' "$file" "$lineno" "$target"
            broken_links=$((broken_links + 1))
        fi
    done < "$link_list"
done < "$file_list"

printf 'check-docs: %s files, %s relative links, %s broken\n' \
    "$checked_files" "$total_links" "$broken_links"

[ "$broken_links" -eq 0 ]
