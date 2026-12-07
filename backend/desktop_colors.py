"""The desktop's colors for the page's rail and toolbar, read from the KDE color scheme."""
import configparser
from pathlib import Path

# The page's rail and toolbar take these colors from the KDE color scheme: (CSS variable, section, key, opacity).
KDE_COLORS = [
    ("--chrome-bg", "Colors:Window", "BackgroundNormal", 1),
    ("--chrome-toolbar", "Colors:Header", "BackgroundNormal", 1),
    ("--chrome-text", "Colors:Window", "ForegroundNormal", 1),
    ("--chrome-muted", "Colors:Window", "ForegroundInactive", 1),
    ("--chrome-line", "Colors:Window", "ForegroundInactive", 0.2),
    ("--chrome-hover", "Colors:Selection", "BackgroundNormal", 0.25),
    ("--chrome-select", "Colors:Selection", "BackgroundNormal", 1),
    ("--chrome-select-text", "Colors:Selection", "ForegroundNormal", 1),
    ("--chrome-control", "Colors:Button", "BackgroundNormal", 1),
    ("--chrome-control-line", "Colors:Button", "ForegroundInactive", 0.35),
]
KDEGLOBALS = Path.home() / ".config" / "kdeglobals"


def rgba(value, opacity):
    """A CSS color from a KDE "red,green,blue" value; None when the value is not one."""
    parts = [part.strip() for part in value.split(",")[:3]]
    if len(parts) != 3 or not all(part.isdigit() for part in parts):
        return None
    return f"rgba({','.join(parts)},{opacity})"


def kde_colors(path=KDEGLOBALS):
    """CSS variables from the KDE color scheme in kdeglobals; empty outside KDE or when it can't be read."""
    scheme = configparser.ConfigParser(interpolation=None, strict=False)
    try:
        scheme.read(path, encoding="utf-8")
    except (OSError, configparser.Error) as error:
        print(f"KDE colors not read, using the default look: {error}")
        return {}
    colors = {}
    for name, section, key, opacity in KDE_COLORS:
        if section == "Colors:Header" and not scheme.has_section(section):
            section = "Colors:Window"  # older schemes have no header colors
        if color := rgba(scheme.get(section, key, fallback=""), opacity):
            colors[name] = color
    return colors
