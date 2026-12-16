#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
version="$(sed -n 's/^project(BlueCallQt VERSION \([0-9.]*\).*/\1/p' "$repo_root/qt6/CMakeLists.txt")"
[[ -n "$version" ]] || { echo "Cannot determine Qt package version" >&2; exit 1; }
work="${TMPDIR:-/tmp}/bluecall-qt-rpm-$$"
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/bluecall-qt-$version" "$work/rpmbuild"/{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}
cp -a "$repo_root/qt6" "$work/bluecall-qt-$version/qt6"
cp -a "$repo_root/reference" "$work/bluecall-qt-$version/reference"
tar -C "$work" -czf "$work/rpmbuild/SOURCES/bluecall-qt-$version.tar.gz" "bluecall-qt-$version"
rpmbuild -ba "$repo_root/qt6/packaging/rpm/bluecall-qt.spec" \
  --define "_topdir $work/rpmbuild" \
  --define "_sourcedir $work/rpmbuild/SOURCES"
mkdir -p "$repo_root/qt6/dist"
cp -a "$work/rpmbuild/RPMS" "$repo_root/qt6/dist/"
cp -a "$work/rpmbuild/SRPMS" "$repo_root/qt6/dist/"
echo "RPMs written to qt6/dist/ (migration preview; build and desktop validation still required)."
