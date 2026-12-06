#!/bin/sh
# Builds the backend inside the Flatpak SDK. A binary built on a newer system than the runtime
# fails there with "GLIBC_x.y not found".
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
flatpak run --user --share=network --filesystem="$root" --command=sh org.freedesktop.Sdk//25.08 -c '
set -eu
cd "$1"
python3 -m venv desktop/build/sdk-venv
desktop/build/sdk-venv/bin/pip install -r requirements.txt -r desktop/requirements-build.txt
desktop/build/sdk-venv/bin/pyinstaller --noconfirm --distpath desktop/build/backend --workpath desktop/build/pyi desktop/backend.spec
' sh "$root"
