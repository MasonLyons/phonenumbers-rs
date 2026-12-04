#!/usr/bin/env bash
# Update the vendored upstream inputs to libphonenumber / python-phonenumbers
# VERSION and regenerate everything derived from them.
#
#   tools/sync_upstream.sh 9.0.45
#
# Inputs (both must have a vVERSION tag):
#   google/libphonenumber           resources/  -> vendor/libphonenumber/
#   daviddrysdale/python-phonenumbers python/   -> vendor/python-phonenumbers/python/
# Regenerated:
#   vendor/supplement/*.tsv, crates/pn-metadata/src/generated/,
#   tests/vectors/vectors.jsonl, version strings in the READMEs and pn-core docs
#
# Leaves the changes in the working tree; it does not commit or verify.
# Verify with the metadata, test and pytest steps in .github/workflows/ci.yml.
set -euo pipefail

version="${1:?usage: tools/sync_upstream.sh VERSION (e.g. 9.0.45)}"
version="${version#v}"
root="$(cd "$(dirname "$0")/.." && pwd)"
old="$(sed 's/^v//' "$root/vendor/libphonenumber/VERSION")"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

fetch() { # repo dir subdir
    git clone -q --depth 1 --branch "v$version" --filter=blob:none --sparse \
        "https://github.com/$1.git" "$work/$2" 2>/dev/null
    git -C "$work/$2" sparse-checkout set "$3"
}
echo "fetching upstream v$version (vendored: v$old)"
fetch google/libphonenumber lpn resources
fetch daviddrysdale/python-phonenumbers ppn python

lpn="$root/vendor/libphonenumber"
for f in PhoneNumberAlternateFormats.xml PhoneNumberMetadata.xml \
         PhoneNumberMetadataForTesting.xml ShortNumberMetadata.xml; do
    cp "$work/lpn/resources/$f" "$lpn/$f"
done
for d in carrier geocoding timezones; do
    rsync -a --delete "$work/lpn/resources/$d/" "$lpn/$d/"
done
rsync -a --delete "$work/lpn/resources/test/" "$lpn/testdata/"
echo "v$version" > "$lpn/VERSION"

rsync -a --delete --exclude phonenumberslite --exclude __pycache__ \
    "$work/ppn/python/" "$root/vendor/python-phonenumbers/python/"

cd "$root"
python3 tools/gen_geo_supplement.py
python3 tools/gen_locale_tsv.py
cargo run -q -p xtask -- sync-metadata
python3 tools/difftest/gen_vectors.py --out tests/vectors/vectors.jsonl

if [ "$old" != "$version" ]; then
    sed -i "s/\b${old//./\\.}\b/$version/g" README.md crates/*/README.md crates/pn-core/src/lib.rs
fi
echo "synced to v$version"
