"""Map viewer defaults. A repository can supply its own via hdkit_site.mapview_settings."""
import os
from pathlib import Path


def site_adapter():
    try:
        import hdkit_site
    except ModuleNotFoundError as exc:
        if exc.name != "hdkit_site":
            raise
        return None
    return hdkit_site


def site_settings() -> dict:
    settings = getattr(site_adapter(), "mapview_settings", None)
    return settings() if settings else {}


def output_root() -> Path:
    return Path(os.environ.get("MAPVIEW_OUT") or site_settings().get("out", "mapview-out"))
