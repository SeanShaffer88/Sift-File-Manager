#!/usr/bin/env bash
# Push a job's output to a ref, because the log API is unreachable from the
# environment this project is developed in.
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
# megabytes. 12000 lines covers two workspaces linted, tested and built.
if [ "$(wc -l < /tmp/report.txt)" -gt 12000 ]; then
  tail -n 12000 /tmp/report.txt > /tmp/report.tail
  mv /tmp/report.tail /tmp/report.txt
fi

# The resolved dependency graph of the outer workspace travels back as a file of
# its own. It can only be produced where crates.io is reachable, it is thousands
# of lines long, and it has to be committed byte for byte — so it must not be
# mixed into, or cut off with, the log above.
lock="${GITHUB_WORKSPACE:-.}/native/Cargo.lock"
rm -f /tmp/Cargo.lock.published
if [ -f "$lock" ]; then
  cp "$lock" /tmp/Cargo.lock.published
fi

cd "${GITHUB_WORKSPACE:-.}" || exit 0
remote="https://x-access-token:${GITHUB_TOKEN:-}@github.com/${GITHUB_REPOSITORY}.git"

# A fresh orphan branch every run: no merge conflicts, no history to reconcile,
# and a reader only ever needs the newest one.
git checkout --orphan "ci-log-${os}" 2>/dev/null || git checkout -B "ci-log-${os}"
git rm -rf --cached . > /dev/null 2>&1 || true
cp /tmp/report.txt "./ci-${os}.log"
git add -f "./ci-${os}.log"
if [ -f /tmp/Cargo.lock.published ]; then
  cp /tmp/Cargo.lock.published "./ci-${os}.Cargo.lock"
  git add -f "./ci-${os}.Cargo.lock"
fi
git -c user.name="sift-ci" -c user.email="ci@sift.local" \
    commit -q -m "ci log: ${os} ${GITHUB_SHA:-?} (${stamp})"
git push -q --force "$remote" "HEAD:refs/heads/ci-log-${os}" && echo "pushed ci-log-${os}"
