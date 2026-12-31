#!/bin/sh
# Builds Yard and links its command and agent skills to this checkout.
set -eu
cd "$(dirname "$0")"
here=$(pwd)

(cd ui && trunk build --release)
cargo build --release -p yard

mkdir -p "$HOME/.local/bin"
ln -sfn "$here/target/release/yard" "$HOME/.local/bin/yard"
if [ -d "$HOME/.agents/skills" ]; then
	for skill in "$here"/skills/*; do
		ln -sfn "$skill" "$HOME/.agents/skills/${skill##*/}"
	done
fi
"$here/target/release/yard" stop
echo "Yard is installed: run yard open"
