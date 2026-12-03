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

# A pull request run starts alongside the push run for the same commit, and
# tests something slightly different: the merge with the base branch. Were both
# to write one ref, the slower would overwrite the other, a reader could not
# tell which they had, and now and then the two pushes would collide. So a pull
# request run writes a ref of its own.
#
# The same goes for the two kinds of run that publish something: a release (a
# tag), and a request to give an earlier release its setup program. Each is
# started beside ordinary runs and must be readable after them.
#
# These refs do not pile up. There are four jobs that publish a log (windows,
# linux, engine, release) and four kinds of run, so sixteen names at most, and
# each is one commit with no parent, pushed by force over the last run of its
# kind. What it replaces is left unreachable, and GitHub collects it. Nothing
# has to be cleaned out, and a ref that is no longer written (a job renamed)
# can be deleted by hand: `git push origin --delete ci-log-<name>`.
ref="ci-log-${os}"
if [ "${GITHUB_EVENT_NAME:-}" = "pull_request" ]; then
  ref="${ref}-pr"
elif [[ "${GITHUB_REF:-}" == refs/tags/* ]]; then
  ref="${ref}-tag"
elif [ -n "${INSTALLER_FOR:-}" ]; then
  ref="${ref}-earlier"
fi

{
  echo "job: native / ${os}"
  echo "event: ${GITHUB_EVENT_NAME:-?} (${GITHUB_REF:-?})"
  echo "commit: ${GITHUB_SHA:-?}"
  # On a pull request the commit above is the merge that was tested; this is
  # the branch commit that was merged into the base to make it.
  if [ -n "${PR_HEAD_SHA:-}" ]; then
    echo "merge of: ${PR_HEAD_SHA}"
  fi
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
if [ -f "$lock" ] && [ "$os" != "release" ] && [ "$os" != "engine" ]; then
  cp "$lock" /tmp/Cargo.lock.published
fi

# Anything a job left in ci-extra/ travels too: pictures of the setup program's
# dialogs, and the third-party notices as they were generated. These exist only
# on the runner, and a picture is the one thing a log cannot say. Nothing large:
# a file over 4 MB is left behind and named in the log.
extra="${GITHUB_WORKSPACE:-.}/ci-extra"
rm -rf /tmp/ci-extra.published
if [ -d "$extra" ]; then
  mkdir -p /tmp/ci-extra.published
  (cd "$extra" && find . -type f -size -4096k -print0 | while IFS= read -r -d '' f; do
     mkdir -p "/tmp/ci-extra.published/$(dirname "$f")"
     cp "$f" "/tmp/ci-extra.published/$f"
   done)
  left="$(cd "$extra" && find . -type f -size +4095k | tr '\n' ' ')"
  {
    echo "--- beside this log, under extra/ ---"
    (cd /tmp/ci-extra.published && find . -type f | sort | sed 's|^\./|  |')
    if [ -n "$left" ]; then echo "left behind for being too large: $left"; fi
  } >> /tmp/report.txt
fi

cd "${GITHUB_WORKSPACE:-.}" || exit 0
remote="https://x-access-token:${GITHUB_TOKEN:-}@github.com/${GITHUB_REPOSITORY}.git"

# A fresh orphan branch every run: no merge conflicts, no history to reconcile,
# and a reader only ever needs the newest one.
git checkout --orphan "${ref}" 2>/dev/null || git checkout -B "${ref}"
git rm -rf --cached . > /dev/null 2>&1 || true
cp /tmp/report.txt "./ci-${os}.log"
git add -f "./ci-${os}.log"
if [ -f /tmp/Cargo.lock.published ]; then
  cp /tmp/Cargo.lock.published "./ci-${os}.Cargo.lock"
  git add -f "./ci-${os}.Cargo.lock"
fi
if [ -d /tmp/ci-extra.published ] && [ -n "$(ls -A /tmp/ci-extra.published)" ]; then
  rm -rf ./extra
  cp -r /tmp/ci-extra.published ./extra
  git add -f ./extra
fi
git -c user.name="sift-ci" -c user.email="ci@sift.local" \
    commit -q -m "ci log: ${os} ${GITHUB_EVENT_NAME:-?} ${GITHUB_SHA:-?} (${stamp})"

# The log is the evidence a run is judged on, so failing to publish it fails the
# step. But a push can fail for reasons that pass in seconds, and a job should
# not go red over one of those.
for attempt in 1 2 3; do
  if git push -q --force "$remote" "HEAD:refs/heads/${ref}"; then
    echo "pushed ${ref}"
    exit 0
  fi
  echo "push of ${ref} failed (attempt ${attempt} of 3)"
  sleep $((attempt * 5))
done
echo "::error::could not publish ${ref}"
exit 1
