#!/bin/sh
# Run from a reviewed checkout, or use an independently trusted copy to fetch a signed release.
set -eu
umask 077
if [ "${1:-}" != "--release" ]; then
    exec python3 "$(dirname "$0")/scripts/install.py" "$@"
fi
shift
tag=${1:?Expected vX.Y.Z}
signers=$(realpath "${2:?Expected an SSH allowed signers file}")
shift 2
case "$tag" in *[!v0-9.]*) echo 'Invalid release tag' >&2; exit 1;; esac
printf '%s\n' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+$' || exit 1
test -s "$signers" || { echo 'Missing trusted signers' >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
ref="refs/tags/$tag"
git init -q "$work"
git -C "$work" fetch -q --depth=1 --no-tags https://github.com/Dastari/glass-dms.git "$ref:$ref"
# Verify the signed tag's own name too. An older tag can be served under a newer ref.
git -C "$work" cat-file tag "$ref" > "$work/.git/release-tag"
python3 - "$work/.git/release-tag" "$tag" <<'PY'
from pathlib import Path
import sys

tag = Path(sys.argv[1]).read_text().rstrip()
headers = tag.split("\n\n", 1)[0].splitlines()
if not ("tag " + sys.argv[2] in headers and "type commit" in headers
        and tag.count("-----BEGIN ") == 1
        and "\n-----BEGIN SSH SIGNATURE-----\n" in tag
        and tag.endswith("-----END SSH SIGNATURE-----")):
    sys.exit("Expected an SSH-signed release tag for the requested version")
PY
git -C "$work" -c "gpg.ssh.allowedSignersFile=$signers" -c gpg.minTrustLevel=fully verify-tag "$ref"
git -C "$work" checkout -q --detach "$ref"
python3 "$work/scripts/install.py" "$@"
