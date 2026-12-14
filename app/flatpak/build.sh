#!/bin/sh
# Packs input/ (yiff-shell.deb and libtdjson.so.*, from the linux job of rust.yml) into dist/TelegramLikeBot.flatpak.
set -eu
cd "$(dirname "$0")"
for file in input/yiff-shell.deb input/libtdjson.so.*; do
  [ -e "$file" ] || { echo "Missing $file: download the flatpak-input artifact of the Rust app workflow into app/flatpak/input." >&2; exit 1; }
done
mkdir -p dist
flatpak-builder --user --force-clean --install-deps-from=flathub \
  --repo=build/repo build/app io.github.LaskyWolf.TelegramLikeBot.yml
flatpak build-bundle build/repo dist/TelegramLikeBot.flatpak io.github.LaskyWolf.TelegramLikeBot
