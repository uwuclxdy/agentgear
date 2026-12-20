#!/usr/bin/env bash
# Open today's pin-bump pull request, then close every older open bump PR with exactly
# one `Superseded by #<n>.` comment each, n being today's PR number. Branches are never
# deleted: `delete_branch_on_merge` already removes a merged PR's branch, and stranded
# branches stay for manual cleanup.
#
# A bump PR is this workflow's own: the github-actions app's, same repository, into
# `mommy`, from a `pin-bump/<YYYYMMDD>` head naming a real calendar date. Every other
# PR is left alone. The date embedded in the head decides older and newer: today's open
# PR is the replacement (found, or created then confirmed in a fresh open-PR listing),
# older heads are commented on and closed, and a newer head means this run replays a
# stale day, which refuses to create or close anything. Both paths require a successful,
# complete, well-formed current open-PR listing holding exactly one qualifying open
# replacement before any comment or close; the number written by `gh pr create` is never
# trusted, only the fresh listing's replacement is.
set -euo pipefail   # any failed gh or jq read must abort before the first write
export LC_ALL=C    # `[0-9]` matches exactly the ASCII digits

list_limit=1000   # gh pr list max; a listing that fills it may be truncated
bot_login=app/github-actions
base_ref=mommy

die() {
    printf 'bump-pr: REFUSED: %s\n' "$*" >&2
    exit 1
}

branch=${BRANCH:?BRANCH is not set}
leg_list=${LEG_LIST:?LEG_LIST is not set}
server_url=${GITHUB_SERVER_URL:?GITHUB_SERVER_URL is not set}
repository=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}
run_id=${GITHUB_RUN_ID:?GITHUB_RUN_ID is not set}

for tool in gh jq mktemp rm; do
    command -v "$tool" >/dev/null 2>&1 || die "required tool $tool is not on PATH"
done

case $branch in
    pin-bump/[0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]) ;;
    *) die "branch $branch is not a pin-bump/<YYYYMMDD> head" ;;
esac
branch_date=${branch#pin-bump/}
year=$((10#${branch_date:0:4}))
month=$((10#${branch_date:4:2}))
day=$((10#${branch_date:6:2}))
case $month in
    1|3|5|7|8|10|12) month_days=31 ;;
    4|6|9|11) month_days=30 ;;
    2)
        month_days=28
        if (( year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) )); then
            month_days=29
        fi
        ;;
    *) die "branch $branch does not name a real calendar date" ;;
esac
if (( year == 0 || day < 1 || day > month_days )); then
    die "branch $branch does not name a real calendar date"
fi
body_date=${branch_date:0:4}-${branch_date:4:2}-${branch_date:6:2}

list_open() {
    gh pr list --state open --limit "$list_limit" \
        --json number,state,author,headRefName,baseRefName,isCrossRepository
}

inspect_listing() {
    local json=$1 decision kind value snapshot_seen=0
    replacements=()
    olders=()
    newers=()
    conflicts=()
    if ! decision=$(jq -s -r -e \
        --arg branch "$branch" \
        --arg branch_date "$branch_date" \
        --arg bot "$bot_login" \
        --arg base "$base_ref" \
        --argjson limit "$list_limit" '
        def is_pr_id:
          (type == "number") and (tostring | test("^[1-9][0-9]*$"));
        def is_date:
          . as $s
          | if ($s | test("^[0-9]{8}$")) then
              ($s[0:4] | tonumber) as $y
              | ($s[4:6] | tonumber) as $m
              | ($s[6:8] | tonumber) as $d
              | $y > 0 and $m >= 1 and $m <= 12
              | if . then
                  ([31, (if ($y % 4 == 0 and ($y % 100 != 0 or $y % 400 == 0)) then 29 else 28 end),
                    31, 30, 31, 30, 31, 31, 30, 31, 30, 31][$m - 1]) as $dim
                  | $d >= 1 and $d <= $dim
                else false end
            else false end;
        def is_bump_head:
          if test("^pin-bump/[0-9]{8}$") then (sub("^pin-bump/"; "") | is_date) else false end;
        if (length != 1) or (.[0] | type) != "array" then
          error("listing is not a single JSON array")
        else .[0] end
        | if length >= $limit then error("listing fills its limit; refusing a possibly truncated list") else . end
        | if all(.[];
            (type == "object")
            and (.number | is_pr_id)
            and (.state | type == "string" and (. == "OPEN" or . == "CLOSED" or . == "MERGED"))
            and (.author | type == "object")
            and (.author.login | type == "string")
            and (.headRefName | type == "string")
            and (.baseRefName | type == "string")
            and (.isCrossRepository | type == "boolean")
          ) then . else error("the open-PR listing is not the expected shape") end
        | if ([.[].number] | length) == ([.[].number] | unique | length) then .
          else error("duplicate PR numbers in the listing") end
        | . as $rows
        | ([$rows[] | select(.state == "OPEN" and .headRefName == $branch)]) as $same_head
        | ([$same_head[] | select(.author.login == $bot and .baseRefName == $base and .isCrossRepository == false)]) as $replacement_rows
        | ([$same_head[] | select(.baseRefName == $base and .isCrossRepository == false and .author.login != $bot)]) as $conflict_rows
        | ([$rows[] | select(.state == "OPEN")
             | select(.headRefName | is_bump_head)
             | select(.author.login == $bot and .baseRefName == $base and .isCrossRepository == false)
             | { number: .number, date: (.headRefName | sub("^pin-bump/"; "")) }]) as $bumps
        | ([$replacement_rows[].number] | sort) as $repl
        | ([$bumps[] | select(.date < $branch_date) | .number] | sort) as $older
        | ([$bumps[] | select(.date > $branch_date) | .number] | sort) as $newer
        | "snapshot\tok",
          ($repl[] | "replacement\t\(.)"),
          ($older[] | "older\t\(.)"),
          ($newer[] | "newer\t\(.)"),
          (($conflict_rows | map(.number) | sort)[] | "conflict\t\(.)")
    ' <<< "$json"); then
        die 'the open-PR listing is not a valid complete snapshot'
    fi
    [ -n "$decision" ] || die 'the open-PR listing produced no snapshot'
    while IFS=$'\t' read -r kind value; do
        case $kind in
            snapshot)
                [ "$value" = ok ] || die 'the open-PR snapshot header is malformed'
                snapshot_seen=$((snapshot_seen + 1))
                ;;
            replacement|older|newer|conflict)
                case $value in
                    ''|*[!0-9]*) die 'the open-PR snapshot holds a malformed PR number' ;;
                esac
                case $kind in
                    replacement) replacements+=("$value") ;;
                    older) olders+=("$value") ;;
                    newer) newers+=("$value") ;;
                    conflict) conflicts+=("$value") ;;
                esac
                ;;
            *) die 'the open-PR snapshot holds an unknown line' ;;
        esac
    done <<< "$decision"
    [ "$snapshot_seen" -eq 1 ] || die 'the open-PR snapshot is incomplete'
}

snapshot() {
    local listing
    if ! listing=$(list_open); then
        die 'could not read the open-PR listing'
    fi
    inspect_listing "$listing"
}

refuse_conflicts() {
    [ "${#conflicts[@]}" -eq 0 ] \
        || die "open PR(s) ${conflicts[*]/#/#} on branch $branch are not the workflow bot's; refusing to guess the replacement"
}

snapshot
refuse_conflicts
if [ "${#newers[@]}" -gt 0 ]; then
    die "newer bump PRs ${newers[*]/#/#} are already open; refusing to create or close anything"
fi
if [ "${#replacements[@]}" -gt 1 ]; then
    die "PRs ${replacements[*]/#/#} all claim branch $branch; refusing to guess the replacement"
fi

created=0
if [ "${#replacements[@]}" -eq 0 ]; then
    body=$(mktemp)
    trap 'rm -f -- "$body"' EXIT
    {
        printf '## What does this PR do\n\n'
        printf "Bumps the docker leg pins \`pin-staleness\` marked stale on the %s run: %s.\n\n" "$body_date" "$leg_list"
        printf "Every bumped leg passed its \`run.sh <leg>\` leg on this branch: %s/%s/actions/runs/%s. The bump run never merges; these pins are only current again once this lands.\n" "$server_url" "$repository" "$run_id"
    } > "$body"
    if ! gh pr create --base "$base_ref" --head "$branch" \
        --title "test(docker): bump the $leg_list leg pins" --body-file "$body"; then
        die "gh pr create failed for $branch; closing nothing"
    fi
    created=1
    snapshot
    refuse_conflicts
    if [ "${#newers[@]}" -gt 0 ]; then
        die "newer bump PRs ${newers[*]/#/#} appeared while this run opened $branch; the new PR stays open and nothing was closed"
    fi
    if [ "${#replacements[@]}" -eq 0 ]; then
        die "the fresh open-PR listing shows no replacement for $branch; closing nothing"
    fi
    if [ "${#replacements[@]}" -gt 1 ]; then
        die "PRs ${replacements[*]/#/#} all claim branch $branch in the fresh listing; closing nothing"
    fi
fi

replacement=${replacements[0]}
if [ "$created" -eq 1 ]; then
    printf 'bump-pr: opened PR #%s for %s\n' "$replacement" "$branch"
else
    printf 'bump-pr: PR #%s for %s is already open\n' "$replacement" "$branch"
fi

if [ "${#olders[@]}" -eq 0 ]; then
    printf 'bump-pr: no older bump PRs to close\n'
fi
failures=()
for number in "${olders[@]}"; do
    if ! gh pr comment "$number" --body "Superseded by #$replacement."; then
        printf 'bump-pr: failed to comment on PR #%s\n' "$number" >&2
        failures+=("#$number comment")
        continue
    fi
    if ! gh pr close "$number"; then
        printf 'bump-pr: failed to close PR #%s\n' "$number" >&2
        failures+=("#$number close")
    else
        printf 'bump-pr: closed PR #%s as superseded by #%s\n' "$number" "$replacement"
    fi
done
if [ "${#failures[@]}" -gt 0 ]; then
    printf 'bump-pr: failed: %s\n' "${failures[*]}" >&2
    exit 1
fi
