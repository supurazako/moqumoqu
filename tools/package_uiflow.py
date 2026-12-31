#!/usr/bin/env python3
"""Builds the UIFlow2 distribution zip from the repository examples."""

import argparse
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
UIFLOW_DIR = ROOT / "examples" / "vpl-demo" / "uiflow"
ROOT_FILES = ["LICENSE", "LICENSE-MIT", "LICENSE-APACHE"]
UIFLOW_FILES = [
    "Moqumoqu.m5b2",
    "Moqumoqu.py",
    "moqumoqu_moqt_basic.m5f2",
    "moqumoqu_vpl_basic.m5f2",
    "moqumoqu_vpl_event_basic.m5f2",
    "moqumoqu_vpl_event_tab5.m5f2",
    "README.md",
]


def build_archive(version: str, output: Path) -> None:
    missing = [
        str(path)
        for path in [ROOT / name for name in ROOT_FILES]
        + [UIFLOW_DIR / name for name in UIFLOW_FILES]
        if not path.is_file()
    ]
    if missing:
        raise SystemExit("missing files: " + ", ".join(missing))

    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name in ROOT_FILES:
            archive.write(ROOT / name, arcname=name)
        for name in UIFLOW_FILES:
            archive.write(UIFLOW_DIR / name, arcname=name)
    print(f"built {output} (UIFlow2 {version})")


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", default="0.1.1")
    parser.add_argument(
        "--out",
        type=Path,
        help="output zip path (default: dist/Moqumoqu-UIFlow-<version>.zip)",
    )
    args = parser.parse_args()
    output = args.out or ROOT / "dist" / f"Moqumoqu-UIFlow-{args.version}.zip"
    build_archive(args.version, output)


if __name__ == "__main__":
    main()
