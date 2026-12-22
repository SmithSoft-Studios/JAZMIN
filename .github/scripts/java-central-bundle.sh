#!/usr/bin/env bash
# Makes the bundle that Maven Central takes (https://central.sonatype.org/publish/publish-portal-upload/) from the
# folder the "Java package" workflow builds and tests: jazmin.jar, jazmin-sources.jar, jazmin-javadoc.jar, jazmin.pom.
#
#   java-central-bundle.sh <folder with the four files> <bundle.zip to write>
#
# The files are the ones that were tested: nothing is built again here. Each is signed with the GPG key that is
# already in the keyring (its passphrase in MAVEN_GPG_PASSPHRASE, never on a command line), and gets its MD5 and
# SHA-1 beside it. A version that ends in -SNAPSHOT is refused, unless ALLOW_SNAPSHOT=1 (a trial that is not sent).
set -euo pipefail

from=$1
out=$2
version=$(sed -n 's:^  <version>\(.*\)</version>$:\1:p' "$from/jazmin.pom" | head -n 1)
test -n "$version"
case "$version" in
  *-SNAPSHOT) if [ "${ALLOW_SNAPSHOT:-}" != 1 ]; then echo "::error::$version is not a release version"; exit 1; fi ;;
esac

work=$(mktemp -d)
folder="$work/za/co/smithsoft/jazmin/$version"
mkdir -p "$folder"
cp "$from/jazmin.jar" "$folder/jazmin-$version.jar"
cp "$from/jazmin-sources.jar" "$folder/jazmin-$version-sources.jar"
cp "$from/jazmin-javadoc.jar" "$folder/jazmin-$version-javadoc.jar"
cp "$from/jazmin.pom" "$folder/jazmin-$version.pom"

cd "$folder"
for file in "jazmin-$version.jar" "jazmin-$version-sources.jar" "jazmin-$version-javadoc.jar" "jazmin-$version.pom"; do
  gpg --batch --yes --pinentry-mode loopback --passphrase-fd 3 --armor --detach-sign "$file" 3<<<"$MAVEN_GPG_PASSPHRASE"
  gpg --batch --verify "$file.asc" "$file" 2>/dev/null
  md5sum "$file" | cut -c1-32 | tr -d '\n' > "$file.md5"
  sha1sum "$file" | cut -c1-40 | tr -d '\n' > "$file.sha1"
done
# Four files, each with a signature and two checksums, and nothing else.
test "$(ls | wc -l)" -eq 16

cd "$work"
rm -f "$out"
zip -q -r "$out" za
unzip -l "$out"
rm -rf "$work"
