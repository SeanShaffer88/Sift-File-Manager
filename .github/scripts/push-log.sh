#!/usr/bin/env bash
# Push a failing job's output to a ref, because the log API is unreachable from
# the environment this project is developed in.
#
# Deliberately dependency-free: git and the token Actions already provides. No
# gh, no jq, no artifact download — anything that needs a second network service
# would reintroduce the problem this exists to solve.
set -uo pipefail

os="${1:-unknown}"
log="${GITHUB_WORKSPACE:-.}/ci.log"
stamp="$(date -u +%Y-%m-%dT%H:%M:%SZ)"

{
  echo "job: native / ${os}"
  echo "commit: ${GITHUB_SHA:-?}"
  echo "when: ${stamp}"
  echo "---"
  if [ -f "$log" ]; then
    cat "$log"
  else
    echo "(no log captured — the step failed before it wrote anything)"
  fi
} > /tmp/report.txt

# Keep the tail: compiler errors are at the end, and the whole log can be
# megabytes. 4000 lines is far more than any single failure needs.
if [ "$(wc -l < /tmp/report.txt)" -gt 4000 ]; then
  tail -n 4000 /tmp/report.txt > /tmp/report.tail
  mv /tmp/report.tail /tmp/report.txt
fi

cd "${GITHUB_WORKSPACE:-.}" || exit 0
remote="https://x-access-token:${GITHUB_TOKEN:-}@github.com/${GITHUB_REPOSITORY}.git"

# A fresh orphan branch every run: no merge conflicts, no history to reconcile,
# and a reader only ever needs the newest one.
git checkout --orphan "ci-log-${os}" 2>/dev/null || git checkout -B "ci-log-${os}"
git rm -rf --cached . > /dev/null 2>&1 || true
cp /tmp/report.txt "./ci-${os}.log"
git add -f "./ci-${os}.log"
git -c user.name="sift-ci" -c user.email="ci@sift.local" \
    commit -q -m "ci log: ${os} ${GITHUB_SHA:-?} (${stamp})"
git push -q --force "$remote" "HEAD:refs/heads/ci-log-${os}" && echo "pushed ci-log-${os}"
