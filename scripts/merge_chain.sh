#!/bin/bash
# Merge pull requests one after another, each only when every check passed (docs/FAILURES.md 1a–1c).
#
#   scripts/merge_chain.sh 370 371 372   merge in that order, then wait for the Railway deploy
#   scripts/merge_chain.sh --self-test   check the check filter offline (the gate runs this)
#
# For each PR:
# - bring it up to date with main when it's behind;
# - wait for its checks;
# - rerun a check GitHub cancelled (no runner free), at most twice;
# - stop on anything but SUCCESS, SKIPPED or NEUTRAL, on a conflict, or on no checks;
# - look again for "behind" just before merging.
set -u

# The checks that didn't pass, from `gh pr view --json statusCheckRollup` on stdin; `strict`
# also counts CANCELLED. One name per line, so names with spaces stay whole.
bad_checks() {
  local allowed='["SUCCESS","SKIPPED","NEUTRAL"]'
  [ "${1:-}" = "loose" ] && allowed='["SUCCESS","SKIPPED","NEUTRAL","CANCELLED"]'
  jq -r --argjson ok "$allowed" '.statusCheckRollup[] | select((.conclusion // "") as $c | $ok | index($c) | not) | .name'
}

if [ "${1:-}" = "--self-test" ]; then
  fail=0
  check() { # name, json, mode, expected output
    got=$(echo "$2" | bad_checks "$3" | tr '\n' ';')
    if [ "$got" != "$4" ]; then echo "merge_chain self-test FAILED: $1 (got '$got', want '$4')"; fail=1; fi
  }
  check "all passed" '{"statusCheckRollup":[{"name":"quality","conclusion":"SUCCESS"},{"name":"desktop","conclusion":"SKIPPED"}]}' strict ""
  check "a cancelled check stops it" '{"statusCheckRollup":[{"name":"quality","conclusion":"SUCCESS"},{"name":"desktop","conclusion":"CANCELLED"}]}' strict "desktop;"
  check "a cancelled check may be rerun" '{"statusCheckRollup":[{"name":"desktop","conclusion":"CANCELLED"}]}' loose ""
  check "a failure is never rerun" '{"statusCheckRollup":[{"name":"quality","conclusion":"FAILURE"}]}' loose "quality;"
  check "a running check isn't a pass" '{"statusCheckRollup":[{"name":"quality","conclusion":null,"status":"IN_PROGRESS"}]}' strict "quality;"
  check "a check name with spaces" '{"statusCheckRollup":[{"name":"The app'"'"'s NSE records, re-run on fresh files","conclusion":"SUCCESS"}]}' strict ""
  [ $fail = 0 ] && echo "merge_chain self-test passed"
  exit $fail
fi

cd "$(git rev-parse --show-toplevel)" || exit 1
for pr in "$@"; do
  for attempt in 1 2 3; do
    st=$(gh pr view "$pr" --json mergeStateStatus --jq .mergeStateStatus)
    case "$st" in
      BEHIND) gh pr update-branch "$pr" >/dev/null 2>&1 || { echo "update failed $pr"; exit 1; }; echo "updated $pr with main"; sleep 30 ;;
      DIRTY) echo "conflict at $pr"; exit 1 ;;
    esac
    for _ in $(seq 1 90); do
      c=$(gh pr view "$pr" --json statusCheckRollup --jq '[.statusCheckRollup[]|.status]|join(" ")' 2>/dev/null)
      case "$c" in *IN_PROGRESS*|*QUEUED*|*PENDING*|*WAITING*|"") sleep 40 ;; *) break ;; esac
    done
    json=$(gh pr view "$pr" --json statusCheckRollup)
    [ "$(echo "$json" | jq '.statusCheckRollup | length')" = 0 ] && { echo "stop at $pr: no checks"; exit 1; }
    bad=$(echo "$json" | bad_checks strict | paste -sd ';' -)
    failed=$(echo "$json" | bad_checks loose | paste -sd ';' -)
    if [ -n "$bad" ] && [ -z "$failed" ] && [ "$attempt" -lt 3 ]; then
      br=$(gh pr view "$pr" --json headRefName --jq .headRefName)
      run=$(gh run list --branch "$br" --workflow CI --limit 1 --json databaseId --jq '.[0].databaseId')
      gh run rerun "$run" --failed >/dev/null 2>&1; echo "rerun cancelled $bad on $pr"; sleep 60; continue
    fi
    [ -n "$bad" ] && { echo "stop at $pr: not all checks passed: $bad"; exit 1; }
    [ "$(gh pr view "$pr" --json mergeStateStatus --jq .mergeStateStatus)" = "BEHIND" ] && continue
    break
  done
  echo "checks $pr: all passed"
  gh pr merge "$pr" --merge >/dev/null 2>&1
  gh pr view "$pr" --json state --jq .state | grep -q MERGED || { echo "not merged $pr"; exit 1; }
  echo "merged $pr"
done
last=${*: -1}
s=""
for _ in $(seq 1 60); do
  s=$(railway deployment list --service gm-api --json 2>/dev/null | jq -r '.[0] | (.status)+" "+(.meta.commitMessage // "" | .[0:60])')
  case "$s" in SUCCESS*"#$last"*|FAILED*|CRASHED*) break ;; esac
  sleep 30
done
echo "deploy: $s"
