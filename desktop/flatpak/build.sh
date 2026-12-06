#!/bin/sh
# Packs desktop/dist/linux-unpacked (from npm run dist:linux) into desktop/dist/TelegramLikeBot.flatpak.
set -eu
cd "$(dirname "$0")/.."
flatpak-builder --user --force-clean --install-deps-from=flathub \
  --repo=build/flatpak-repo build/flatpak-build flatpak/io.github.LaskyWolf.TelegramLikeBot.yml
flatpak build-bundle build/flatpak-repo dist/TelegramLikeBot.flatpak io.github.LaskyWolf.TelegramLikeBot
