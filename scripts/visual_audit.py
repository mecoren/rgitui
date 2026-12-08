#!/usr/bin/env python3
"""Compare rgitui screenshot runs for layout drift and palette conformance.

Usage:
    python scripts/visual_audit.py --before test_output/before --after test_output/after \
        --report test_output/audit --theme dark

Paired PNGs are compared by file name.  Layout drift is measured from strong
full-height/full-width edges (panel dividers); the after screenshots are also
checked for the flat colours the active Argus theme should paint.  Exits
non-zero when a structural edge moved by more than the tolerance or a required
colour is absent.

Needs Pillow and numpy (development tools only; nothing in the app depends on
this script).
"""

import argparse
import json
import sys
from pathlib import Path

import numpy as np
from PIL import Image

# Flat colours Argus 0.8.0 paints, composited over the opaque window ground.
# Values come from resources/theme.json; alpha tokens are composited here the
# way the renderer does.
THEMES = {
    "dark": {
        "window-bg": "#202020",
        "layer": "#282828",
        "control": "#353535",
        "flyout": "#282930",
        "accent": "#4cc2ff",
        "text": "#f1f2f6",
    },
    "light": {
        "window-bg": "#f3f3f3",
        "layer": "#f9f9f9",
        "control": "#fdfdfd",
        "flyout": "#fafafc",
        "accent": "#0067c0",
        "text": "#1b1c22",
    },
}


def hex_rgb(value: str) -> np.ndarray:
    value = value.lstrip("#")
    return np.array([int(value[i : i + 2], 16) for i in (0, 2, 4)], dtype=np.float32)


def load(path: Path) -> np.ndarray:
    return np.asarray(Image.open(path).convert("RGB"), dtype=np.float32)


def edges(lum: np.ndarray, axis: int, limit: int = 12) -> list[int]:
    """Positions of the strongest long edges along `axis` (1 = x, 0 = y)."""
    diff = np.abs(np.diff(lum, axis=axis))
    score = diff.mean(axis=0 if axis == 1 else 1)
    order = np.argsort(score)[::-1]
    floor = 0.35 * float(score.max()) if score.size else 0.0
    picked: list[int] = []
    for index in order:
        if score[index] < floor or len(picked) >= limit:
            break
        if all(abs(int(index) - other) > 8 for other in picked):
            picked.append(int(index))
    return sorted(picked)


def nearest_missing(before: list[int], after: list[int], tolerance: int) -> list[int]:
    missing = []
    for position in before:
        if not after or min(abs(position - other) for other in after) > tolerance:
            missing.append(position)
    return missing


def colour_share(image: np.ndarray, rgb: np.ndarray) -> float:
    distance = np.abs(image - rgb).max(axis=2)
    return float((distance <= 2).mean())


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--before", type=Path, required=True)
    parser.add_argument("--after", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    parser.add_argument("--theme", choices=sorted(THEMES), default="dark")
    parser.add_argument("--tolerance", type=int, default=1)
    parser.add_argument(
        "--edges",
        choices=("both", "vertical", "horizontal", "none"),
        default="both",
        help="which structural edges to compare; use 'vertical' for the layout gate, "
        "because Fluent deliberately removes some horizontal divider lines",
    )
    args = parser.parse_args()

    args.report.mkdir(parents=True, exist_ok=True)
    expected = {name: hex_rgb(value) for name, value in THEMES[args.theme].items()}
    results = []
    failures = []

    before_files = {p.name: p for p in args.before.glob("*.png")}
    after_files = {p.name: p for p in args.after.glob("*.png")}
    for name in sorted(set(before_files) & set(after_files)):
        before = load(before_files[name])
        after = load(after_files[name])
        entry: dict = {"image": name}
        if before.shape != after.shape:
            entry["size"] = [list(before.shape[:2]), list(after.shape[:2])]
            failures.append(f"{name}: size changed {before.shape[:2]} -> {after.shape[:2]}")
            results.append(entry)
            continue

        lum_before = before @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        lum_after = after @ np.array([0.2126, 0.7152, 0.0722], dtype=np.float32)
        entry["vertical"] = {
            "before": edges(lum_before, axis=1),
            "after": edges(lum_after, axis=1),
        }
        entry["horizontal"] = {
            "before": edges(lum_before, axis=0),
            "after": edges(lum_after, axis=0),
        }
        missing_x = nearest_missing(
            entry["vertical"]["before"], entry["vertical"]["after"], args.tolerance
        )
        missing_y = nearest_missing(
            entry["horizontal"]["before"], entry["horizontal"]["after"], args.tolerance
        )
        entry["missing_edges"] = {"x": missing_x, "y": missing_y}
        if args.edges in ("both", "vertical") and missing_x:
            failures.append(f"{name}: vertical edges moved at x={missing_x}")
        if args.edges in ("both", "horizontal") and missing_y:
            failures.append(f"{name}: horizontal edges moved at y={missing_y}")

        shares = {name_: round(colour_share(after, rgb), 5) for name_, rgb in expected.items()}
        entry["colours"] = shares
        results.append(entry)

    # Main surfaces should show the window ground and the layered card; not
    # every screenshot shows every colour (a dialog covers the workspace).
    if results:
        main = next((r for r in results if "colours" in r), None)
        if main is not None:
            for required in ("window-bg", "text"):
                if main["colours"].get(required, 0.0) <= 0.0:
                    failures.append(f"{main['image']}: {required} colour not painted")

    (args.report / "audit.json").write_text(
        json.dumps({"theme": args.theme, "results": results, "failures": failures}, indent=2),
        encoding="utf-8",
    )
    lines = [f"# Visual audit ({args.theme})", ""]
    for entry in results:
        if "colours" not in entry:
            continue
        lines.append(f"## {entry['image']}")
        lines.append(f"- missing x edges: {entry['missing_edges']['x']}")
        lines.append(f"- missing y edges: {entry['missing_edges']['y']}")
        lines.append(
            "- colours: "
            + ", ".join(f"{key} {value:.3%}" for key, value in entry["colours"].items())
        )
        lines.append("")
    if failures:
        lines.append("## Failures")
        lines.extend(f"- {failure}" for failure in failures)
    else:
        lines.append("No failures.")
    (args.report / "audit.md").write_text("\n".join(lines) + "\n", encoding="utf-8")

    for failure in failures:
        print(f"FAIL {failure}")
    print(f"wrote {args.report / 'audit.md'}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
