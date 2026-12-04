"""Fail when a page in zensical.toml's nav has no built HTML page.

Zensical skips a symlinked docs folder that is not listed in `watch` without a
warning, and `zensical build --strict` still passes, so the site would ship
without that folder's pages.

Usage: uv run python .github/scripts/check-docs-nav.py
"""

import sys
import tomllib
from collections.abc import Iterator
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def nav_pages(entries: list) -> Iterator[str]:
    for entry in entries:
        items = entry.values() if isinstance(entry, dict) else [entry]
        for item in items:
            if isinstance(item, list):
                yield from nav_pages(item)
            else:
                yield item


def built_path(site_dir: Path, page: str) -> Path:
    source = Path(page)
    if source.stem == "index":
        return site_dir / source.parent / "index.html"
    return site_dir / source.with_suffix("") / "index.html"


def main() -> int:
    project = tomllib.loads((ROOT / "zensical.toml").read_text())["project"]
    site_dir = ROOT / project.get("site_dir", "site")
    pages = list(nav_pages(project["nav"]))
    missing = [p for p in pages if not built_path(site_dir, p).is_file()]
    if missing:
        for page in missing:
            print(
                f"error: nav page {page} was not built to {built_path(site_dir, page).relative_to(ROOT)}",
                file=sys.stderr,
            )
        print(
            "Run `uv run --group docs zensical build --strict` first. If the page sits in a "
            "symlinked crate folder under docs/, add that folder to `watch` in zensical.toml.",
            file=sys.stderr,
        )
        return 1
    print(f"All {len(pages)} nav pages were built.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
