# PyInstaller spec for the backend. Run from the repository root: pyinstaller desktop/backend.spec
# The backend finds web/dist and fa-autofav.user.js through storage.HERE, the bundle root when packaged.
from pathlib import Path

root = Path(SPECPATH).parent
if not (root / "web" / "dist" / "index.html").exists():
    raise SystemExit("web/dist is missing. Run: npm ci && npm run build, inside web/")

a = Analysis(
    [str(root / "backend" / "favs.py")],
    pathex=[str(root / "backend")],
    datas=[(str(root / "web" / "dist"), "web/dist"), (str(root / "fa-autofav.user.js"), ".")],
    hiddenimports=["server", "furaffinity"],
)
exe = EXE(PYZ(a.pure), a.scripts, [], exclude_binaries=True, name="favs", console=True)
COLLECT(exe, a.binaries, a.datas, name="favs")
