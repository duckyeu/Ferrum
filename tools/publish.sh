#!/bin/bash
# Publishes branches with the private author addresses removed.
# Usage: tools/publish.sh <remote> <local ref>:<remote branch> ...
# Every commit is written again with the same content, names and dates, so the same
# history always gets the same hashes. Local branches do not change.
set -euo pipefail
anonymous='290186264+duckyeu@users.noreply.github.com'
remote=$1; shift
declare -A written
refs=()
for pair in "$@"; do
    source=${pair%%:*}
    while read -r old; do
        [ -n "${written[$old]:-}" ] && continue
        sed_parents=()
        for parent in $(git rev-list --parents -n 1 "$old" | cut -d' ' -s -f2-); do
            sed_parents+=(-e "1,/^\$/s/^parent $parent\$/parent ${written[$parent]}/")
        done
        written[$old]=$(git cat-file commit "$old" |
            sed "${sed_parents[@]}" -e "1,/^\$/s/^\(author\|committer\) \(.*\) <[^>]*> /\1 \2 <$anonymous> /" |
            git hash-object -t commit -w --stdin)
    done < <(git rev-list --reverse --topo-order "$source")
    refs+=("${written[$(git rev-parse "$source")]}:refs/heads/${pair#*:}")
done
for ref in "${refs[@]}"; do
    commit=${ref%%:*}
    if git log --format='%ae%n%ce' "$commit" | sort -u | grep -vxF "$anonymous"; then
        echo 'A commit still has another address. Nothing was published.' >&2; exit 1
    fi
    # The tree has to be the one that was tested.
    git cat-file -e "$commit^{tree}"
done
if [ "$remote" = - ]; then printf '%s\n' "${refs[@]}"; else git push "$(git remote get-url "$remote")" "${refs[@]}"; fi
