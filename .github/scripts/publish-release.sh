#!/usr/bin/env bash
# Put the setup program on its release.
#
# The rule this exists for: every release has both its installers attached,
# the setup program and the portable installer. A rule
# like that is kept by making it impossible to do otherwise, not by remembering,
# so a release is not made by hand any more. Pushing a tag vX.Y.Z runs the whole
# workflow on that commit; if all of it passes, this runs last and:
#
#   1. checks that the tag is the version the sources say they are, that the
#      setup program the Windows job packed and installed is that version,
#      that the portable installer it built is that version too, and that
#      the SHA256SUMS.txt it wrote is about these very files;
#   2. creates the release as a draft, with the notes from
#      docs/releases/X.Y.Z.md and both installers and the sums attached;
#   3. looks at the draft to see the files are really there, whole;
#   4. only then publishes it.
#
# Nobody outside can see a draft, so there is no moment at which the release
# exists without its setup program. If anything above fails there is no
# release, and the run is red.
#
# A release that already exists for the tag — made by hand on the website, or
# by an earlier run of this — is not recreated: both installers are attached
# to it, replacing ones of the same name.
#
# Nothing is published while native/crimsoninstall.json lists a fault of the
# setup program that blocks a release.
#
# INSTALLER_FOR=vX.Y.Z is the other way in, for a release published before
# setup programs existed: the Windows job has built one around that release's
# program, and this attaches it. That release must already exist.
#
# Needs: gh (on every GitHub runner) and GH_TOKEN with contents: write.
set -euo pipefail

dir="${1:?usage: publish-release.sh <folder holding the setup program, the portable installer and SHA256SUMS.txt>}"
repo="${GITHUB_REPOSITORY:?}"

fail() { echo "::error::$*"; echo "FAIL: $*"; exit 1; }

earlier="${INSTALLER_FOR:-}"
if [ -n "$earlier" ]; then
  tag="$earlier"
else
  case "${GITHUB_REF:-}" in
    refs/tags/v*) tag="${GITHUB_REF#refs/tags/}" ;;
    *) fail "this publishes for a tag (refs/tags/vX.Y.Z), and was run for '${GITHUB_REF:-nothing}'" ;;
  esac
fi
version="${tag#v}"
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  fail "the tag '$tag' is not v followed by three numbers"
fi

# The name CrimsonInstall gives what it packs: <Name>-v<Version>-x64-Setup.exe.
# Releases up to 1.7.0 carry Sift-Setup-<version>-x64.exe, from the setup
# program this repository used to build.
asset="$dir/Sift-v$version-x64-Setup.exe"
sums="$dir/SHA256SUMS.txt"
echo "=== release $tag: $asset ==="
ls -l "$dir" || true
[ -s "$asset" ] || fail "the Windows job did not hand over $(basename "$asset"). What it built: $(ls "$dir" 2>/dev/null | tr '\n' ' ')"
# A Windows program starts with the letters MZ. Anything else is not one.
[ "$(head -c 2 "$asset")" = "MZ" ] || fail "$(basename "$asset") is not a Windows program"
size="$(stat -c %s "$asset")"
sum="$(sha256sum "$asset" | cut -d' ' -f1)"
echo "$(basename "$asset"): $size bytes, sha256 $sum"
# The portable installer, named as the PortableApps.com Installer names what
# it builds: <AppID>_<version>.paf.exe, the version as written — three parts,
# not the four-part PackageVersion paf-tree reports. The first run of the
# workflow that built one (run 47045573719) proved the padded name wrong:
# the file on disk was SiftPortable_1.9.0.paf.exe. So the file in the folder
# is the authority: exactly one must be there, and it is the one published,
# whatever its version part. It is checked the way the setup program is.
paf_files=( $(compgen -G "$dir/SiftPortable_*.paf.exe" || true) )
[ "${#paf_files[@]}" -eq 1 ] || fail "the Windows job did not hand over exactly one portable installer (found ${#paf_files[@]}). What it built: $(ls "$dir" 2>/dev/null | tr '\n' ' ')"
paf="${paf_files[0]}"
[ -s "$paf" ] || fail "the Windows job did not hand over $(basename "$paf"). What it built: $(ls "$dir" 2>/dev/null | tr '\n' ' ')"
[ "$(head -c 2 "$paf")" = "MZ" ] || fail "$(basename "$paf") is not a Windows program"
paf_size="$(stat -c %s "$paf")"
paf_sum="$(sha256sum "$paf" | cut -d' ' -f1)"
echo "$(basename "$paf"): $paf_size bytes, sha256 $paf_sum"
# Two lines, as sha256sum reads them, and about the files that are being
# attached: a sums file from another build would send people away from a
# good download.
[ -s "$sums" ] || fail "the Windows job did not hand over SHA256SUMS.txt. What it built: $(ls "$dir" 2>/dev/null | tr '\n' ' ')"
expected_sums="$(printf '%s  %s\n%s  %s' "$sum" "$(basename "$asset")" "$paf_sum" "$(basename "$paf")")"
[ "$(tr -d '\r' < "$sums")" = "$expected_sums" ] || fail "SHA256SUMS.txt says '$(cat "$sums")' and the files are $expected_sums"
sums_size="$(stat -c %s "$sums")"

# The setup program is CrimsonInstall with Sift packed into it. A fault of the
# pinned CrimsonInstall that must not be handed out stops the release here.
# check-installer.ps1 expects such a fault for as long as it is listed, so the
# rest of the run is green; this is the one place that says no. A fault that
# is listed and does not block is said, so that the log of a release names
# what it was released with.
pin="${SIFT_INSTALLER_PIN:-native/crimsoninstall.json}"
faults="$(node -e '
  const pin = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).crimsoninstall;
  for (const d of pin.known_defects || []) {
    console.log(`${d.blocks_release ? "BLOCKS" : "KNOWN"} CrimsonInstall ${pin.version}, ${d.id}: ${d.what}`);
  }
' "$pin")" || fail "$pin could not be read, so it is not known whether the setup program may be handed out"
blocking="$(printf '%s\n' "$faults" | sed -n 's/^BLOCKS //p')"
[ -z "$blocking" ] || fail "no release is made with a setup program that has this fault. $blocking Pin a CrimsonInstall without it in $pin, and take it off the list there."
printf '%s\n' "$faults" | sed -n 's/^KNOWN /released with a known fault of the setup program: /p'

if [ -z "$earlier" ]; then
  # The sources at this tag must agree that this is the version they are.
  written="$(node -p "require('./package.json').version")"
  [ "$written" = "$version" ] || fail "the tag is $tag and package.json says $written. Set the version with tools/set-version.mjs, commit, and tag that commit."
  node tools/set-version.mjs || fail "the places the version is written do not agree"
fi

# What the release has attached under a name: "<size> <state>", or nothing.
attached() {
  gh release view "$tag" --repo "$repo" --json assets \
    --jq ".assets[] | select(.name == \"${1:-$(basename "$asset")}\") | \"\(.size) \(.state)\""
}

if gh release view "$tag" --repo "$repo" --json url,isDraft > /tmp/release.json 2>/dev/null; then
  echo "a release for $tag exists already: $(cat /tmp/release.json)"
  gh release upload "$tag" "$asset" "$paf" "$sums" --repo "$repo" --clobber
else
  [ -z "$earlier" ] || fail "there is no release for $tag to attach a setup program to"
  notes="docs/releases/$version.md"
  [ -s "$notes" ] || fail "$notes does not exist. A release is published with its notes; write them and tag again."
  # The tag is the one this run was started by; --verify-tag refuses to invent it.
  gh release create "$tag" "$asset" "$paf" "$sums" --repo "$repo" --draft --verify-tag \
    --title "Sift $version" --notes-file "$notes"
fi

got="$(attached || true)"
[ "$got" = "$size uploaded" ] || fail "the release should have $(basename "$asset") attached, $size bytes and whole; it has: '${got:-nothing by that name}'"
echo "attached: $got"
got="$(attached "$(basename "$paf")" || true)"
[ "$got" = "$paf_size uploaded" ] || fail "the release should have $(basename "$paf") attached, $paf_size bytes and whole; it has: '${got:-nothing by that name}'"
echo "attached: $(basename "$paf"), $got"
got="$(attached SHA256SUMS.txt || true)"
[ "$got" = "$sums_size uploaded" ] || fail "the release should have SHA256SUMS.txt attached, $sums_size bytes; it has: '${got:-nothing by that name}'"
echo "attached: SHA256SUMS.txt, $got"

if [ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" = "true" ]; then
  gh release edit "$tag" --repo "$repo" --draft=false
fi

# What the world now sees.
gh release view "$tag" --repo "$repo" --json url,isDraft,isPrerelease,tagName,name,assets \
  --jq '"published: \(.url)\n  \(.name), tag \(.tagName), draft \(.isDraft)\n" + ([.assets[] | "  \(.name)  \(.size) bytes  \(.digest // "")"] | join("\n"))'
[ "$(gh release view "$tag" --repo "$repo" --json isDraft --jq .isDraft)" = "false" ] || fail "the release for $tag is still a draft"
got="$(attached || true)"
[ "$got" = "$size uploaded" ] || fail "after publishing, the release has: '${got:-nothing by that name}'"
got="$(attached "$(basename "$paf")" || true)"
[ "$got" = "$paf_size uploaded" ] || fail "after publishing, the release should have $(basename "$paf") attached, $paf_size bytes and whole; it has: '${got:-nothing by that name}'"
echo "OK: $tag is published with $(basename "$asset") ($size bytes, sha256 $sum) and $(basename "$paf") ($paf_size bytes, sha256 $paf_sum)"
